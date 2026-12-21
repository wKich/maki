# Design

## Context

See `proposal.md` - Why.

The authorized call flows through `maki-agent/src/agent/tool_dispatch.rs`:
`run` applies `tool.*.input` hooks (`filter_input`) before `run_inner`, and
`run_native_tool` parses the input, checks mutation blocks, computes the header,
emits `ToolStart`, runs the preview `start` hook, enforces permission, and only
then executes. `permission_scopes()` is called on the invocation inside
`enforce_permission`, so scopes and rules are already computed from the
authorized input.

`PermissionManager::enforce` (`maki-agent/src/permissions.rs`) resolves the
check, offers `permission.prompt` layers, requires an answerable channel,
re-checks, and only then emits
`AgentEvent::PermissionRequest { id, tool, scopes, reason, input }`. Answers are
applied through `apply_decision` using the checked `t2`/`s2` scopes, including
`generalized_scopes` for saved rules. Auto-allowed, denied, plugin-answered, and
unattended calls never emit the event.

Lua tools (`maki-lua/src/api/tool.rs`, `runtime.rs`) dispatch `header`,
`permission_scopes`, `start`, and the handler to the shared Lua thread. Handler
calls get the full `Caps::Handler` ctx; `start` uses `Caps::Start`, which exposes
config and output mode but no dispatch, deadline setting, or `tool_use_id`. Lua
callbacks run under task deadlines/cancellation, and `maki.fn.jobwait` yields
rather than blocking the thread.

The bash plugin (`plugins/bash/init.lua`) already strips a supported leading
`cd <dir> &&` into a workdir via `parse_cd_hint`, and rewrites commands through
the external `rtk` helper via `rtk_rewrite(command, ctx)` (disabled when
`ctx:output_mode() == "full"` or `config.rtk` is false; bounded by
`RTK_REWRITE_TIMEOUT_MS`). Both run in `handler`, after approval. Its
`permission_scopes` callback still analyzes the raw authorized command, and
`header` uses `parse_cd_hint` only for the title.

After `PermissionRequest`, the TUI pushes it into
`maki-ui/src/components/permission_prompt.rs`. `maki-ui/src/app/permission_view.rs`
builds `PermissionPromptViewRequest` and asks the Lua `ui.permission_prompt`
chain, gated per layer by `session_read` and keyed by request id and
generation. The shared normalized prompt model, cause/context, redaction, and
diagnostics belong to `permission-prompt-context`; the built-in prompt body
belongs to `permission-prompt-core-body`; scroll/expand and the view slot are
already shipped.

## Goals / Non-Goals

**Goals:**

- Show the effective execution form (command, workdir, description, rewritten
  indicator, bounded metadata) in the prompt whenever a tool can determine it
  before display, derived from the authorized input.
- Compute it once, only when a prompt is actually needed, and reuse the computed
  form for execution so display and execution cannot diverge or double-run.
- Keep subprocess/IO off the UI thread, bound the work, and fall back to the
  authorized input on any failure.
- Propagate the projection additively to the shared model, event, UI view, and
  Lua view request, gated by `session_read` for Lua, with no authorization
  change.

**Non-Goals:**

- Changing scope computation, rule matching, generalization, saved rules,
  `permission.prompt` decisions, queued answers, or authorization.
- Adding the projection to non-TUI prompts (ACP, SDK, print/headless) or changing
  their behavior.
- Projecting arbitrary tool previews, live updates while the prompt is open, or
  caching projection results across calls.
- Replacing prompt layout, scrolling, expansion, or the view slot.

## Decisions

### 1. Compute the projection at the prompt boundary, not in the view

Add an optional display projection to the shared prompt model, using a working
type such as:

```rust
pub struct PromptProjection {
    pub effective_command: Option<String>,
    pub workdir: Option<String>,
    pub description: Option<String>,
    pub rewritten: bool,
    pub metadata: BTreeMap<String, String>,
}
```

It is attached to the prompt request as `display: Option<PromptProjection>` and
carried additively on `AgentEvent::PermissionRequest`
(`#[serde(default, skip_serializing_if = "Option::is_none")]`), the shared model
(owned by `permission-prompt-context`), the UI prompt request/view request, and
the Lua view request.

The projection is computed inside `PermissionManager::enforce` immediately
before `PermissionRequest` is emitted: after the second check still returns
`NeedsPrompt`, after `permission.prompt` layers decline, after the answer channel
exists and is locked, and after the unattended path is ruled out. That is the
only point where the prompt is known to be needed. The host derives or honors
`rewritten` so `effective_command != input.command` or a projected workdir that
differs from the input's workdir always sets the indicator; a tool can also set
it for other changes.

Alternatives rejected:

- **Compute in the UI when the prompt opens:** puts tool/subprocess work on or
  behind the UI thread, races the first paint, cannot reuse the result for
  execution, and couples display data to the UI.
- **Compute in `run_native_tool` or a `start`/header hook:** runs for
  auto-allowed, denied, plugin-answered, and unattended calls, and can run rtk
  when no prompt will ever appear.
- **Project inside `permission_scopes`:** conflates authorization scopes with
  display data; scopes must stay the raw authorized segments and are computed
  before rules/layers decide whether a prompt is needed.

### 2. Optional tool-facing projection hook with a read-only pre-permission ctx

`ToolInvocation` gains an optional method, working name
`prompt_projection(&self, ctx) -> BoxFuture<'_, Option<PromptProjection>>`,
defaulting to `None`. Lua tools declare an optional
`register_tool({ ..., permission_display = function(input, ctx) ... end })`
callback returning a table with optional `effective_command`, `workdir`,
`description`, `rewritten`, and `metadata`. The host validates the result into
`PromptProjection`, drops unknown keys, and applies size bounds (command/workdir/
description lengths, flat string metadata key/value/entry caps) so a plugin
cannot bloat prompt events; invalid results fall back to `None`.

The callback runs on the Lua thread through a runtime request (spawned so it
cannot stall other Lua requests) under the same scoped deadline/cancel machinery
as other Lua work. Its ctx is a read-only pre-permission capability set like
`Caps::Start`: config, output mode, workflow/audience, session/task identity,
cancelled, and job APIs needed for bounded subprocess work. It exposes no agent
dispatch, `set_deadline`, background/live-UI hooks, or permission changes, so a
projection callback cannot answer, park, or alter the call.

Alternatives rejected:

- **Reuse `header`:** header runs for every call, has no ctx for config/output
  mode, and serves the tool row rather than the permission prompt.
- **Have the bash handler emit a second display event after approval:** the
  user has already answered by then; this cannot fix review-before-run.
- **A frontend-only callback:** not additive for plugin views and not reusable
  by execution.

### 3. One computed projection cached on the invocation and reused by execution

The invocation caches its computed projection in per-call state (the call owns
its invocation, so there is no cross-call cache or cleanup problem). For Lua
tools, `LuaToolInvocation` stores the validated result and passes it into
`Request::CallTool`; the handler ctx exposes it read-only (e.g.
`ctx:prompt_projection()`), only when a projection was actually computed. Bash's
`permission_display` computes `parse_cd_hint` and `rtk_rewrite` once, checking
`ctx:config()` and `ctx:output_mode()` exactly as the handler does today; its
handler reads the cached projection and uses its effective command and workdir
directly instead of calling `parse_cd_hint`/`rtk_rewrite` again. When no
projection is present (auto-allowed calls, timeout/failure, or no callback), the
handler runs its existing path unchanged.

If a projection exists, execution adopts the projected command/workdir as the
reviewed plan rather than re-sampling config/output mode, so a config change
while the prompt is open cannot change what runs behind the user's back. The
existing `rtk_available` availability cache stays as it is; the per-call rewrite
result lives only on the invocation.

Alternatives rejected:

- **Recompute in the handler and display separately:** `rtk_rewrite` is not pure
  and spawns a subprocess; two runs can diverge and waste time.
- **Cache by `tool_use_id` in a shared map:** nested calls may lack or reuse ids,
  and a stale entry could leak across calls.
- **Project only the `cd` stripping and leave rtk after approval:** rtk changes
  the command being reviewed, so the divergence remains.

### 4. Keep authorization on authorized input and current scopes only

The projection never enters permission logic. `check_inner`, `check_escalated`,
`layer.answer`, `apply_decision`, `generalized_scopes`, `PendingRules`,
`PermissionRequest.scopes`, prompt `allow_scopes`, telemetry decision sources,
and answer matching all keep using the authorized input and scopes computed
before projection. The projection is attached to the request only as display
data.

`permission.prompt` is a decision seam, so its request stays the existing
`{ tool, tool_id, input, scopes }` and does not expose the projection. The prompt
body renderer shows effective command/workdir/description and the rewritten
indicator, while the scope and allow rows continue to show the authorized
scopes; saving an allow/deny rule records only the authorized scopes.

Contract tests compare scopes, allow scopes, decisions, session rules, and
persisted rule files with and without a projection (including a projection that
differs from the input) and require identical results.

Alternatives rejected:

- **Use the effective command as the scope or rule pattern:** changes what rules
  match and what the user is deemed to have approved, and breaks existing rules.
- **Expose the projection to `permission.prompt`:** invites decision logic to
  depend on display data and blurs the authorization boundary.

### 5. Additive, content-gated propagation to prompt consumers

`PermissionRequest` gains `display` with a serde default; existing payloads and
consumers keep working. The shared model keeps the field optional, and the UI
`Request`/`PermissionPromptViewRequest` carry it so re-renders, queueing,
expansion, and theme changes never recompute anything. The built-in prompt body
renders the effective form when present (the exact wording/layout is
`permission-prompt-core-body`'s call; it consumes the model field) and keeps the
existing authorized input fallback.

For Lua `ui.permission_prompt`, `req.display` is an additive read-only table
matching the plugin-kit shape: `effective_command = { text, spans, display_only = true }`
when present, plus optional `workdir`, `description`, `rewritten`, and
`metadata`. The host derives theme-bound `spans` for the effective command. It
is content-gated like `input` and `scopes`: only layers holding `session_read`
(and within their ceiling) receive it; others get no projection fields,
`req.redacted == true`, and the existing warn-once behavior. The host-built body
still renders for the user. Non-TUI consumers (ACP, SDK, print/headless) ignore
the new field and keep their prompts, decisions, and output unchanged.

Alternatives rejected:

- **Top-level `req.effective_command`/`req.workdir` fields:** a nested `display`
  table groups the optional projection and makes omission for redaction and
  older payloads unambiguous.
- **Always expose structural projection metadata without `session_read`:**
  `rewritten` and metadata describe content and should follow the same gate as
  `input`/`scopes`.

### 6. Bound time, cancellation, stale work, and fallback across threads

Projection happens in agent dispatch/Tokio and on the Lua thread, never on the
UI thread. The host races the tool's projection future against a dedicated
`PROMPT_PROJECTION_TIMEOUT` (sized to cover the bash rewrite budget, capped by
any remaining call deadline) and the call's cancel/moved withdrawal. The Lua
side runs the callback under a matching task deadline/cancel scope so a parked
jobwait is abandoned and does not hold the Lua thread.

If the call is cancelled or moved during projection, no `PermissionRequest` is
emitted, the invocation cache dies with the call, and a late reply is dropped.
Once emitted, the projection is immutable request data tied to the request id
and queue entry; queue advance, answer, or cancel removes it with the request,
and the existing request-id/generation checks drop stale Lua view replies. On
timeout, throw, invalid result, cancellation, or unsupported tool, the host logs
structurally and proceeds with `display: None`: the prompt shows authorized
input and remains answerable, and the handler performs its normal rewrite path.

Alternatives rejected:

- **Wait indefinitely for display:** could hold the prompt and the Lua thread;
  the per-tool rtk timeout alone is not a bound on arbitrary plugin callbacks.
- **Show the prompt immediately and patch it when projection lands:** changes
  what the user reviews after it appears and complicates stale/answer handling;
  the chosen bound keeps the first display authoritative with a safe fallback.

### 7. Risks and mitigations around non-pure rewrites

`rtk rewrite` is a local subprocess and runs before approval for prompted calls
when enabled. This is accepted because projection is computed only for calls
that will prompt, is bounded, and is optional per tool; disabling rtk or full
output mode skips it exactly as the handler does today. Projection timeout or
failure remains a documented fallback where the prompt shows raw input and the
handler still rewrites at execution; execution reuse eliminates divergence
whenever projection succeeds.

## Implementation Shape

- `maki-agent` shared prompt model (coordinated with `permission-prompt-context`)
  and `maki-agent/src/tools/registry.rs`: `PromptProjection` type, additive
  `display` field, `ToolInvocation::prompt_projection` default `None`, and
  projection size bounds.
- `maki-agent/src/permissions.rs`: `enforce` accepts an optional projection
  provider, calls it only after the final `NeedsPrompt` check, before emitting
  `PermissionRequest`; adds `display` to the event; leaves check/layers/
  `apply_decision`/`generalized_scopes` untouched.
- `maki-agent/src/agent/tool_dispatch.rs`: `enforce_permission`/`gate` pass a
  provider that calls `inv.prompt_projection(ctx)` raced with the projection
  timeout, call cancel, and moved withdrawal; logs failures/fallbacks.
- `maki-lua/src/api/tool.rs` and `runtime.rs`: parse/validate
  `permission_display`, dispatch a bounded/spawned projection request with a
  read-only pre-permission ctx, cache the validated result on the invocation,
  pass it into `CallTool`, and expose it read-only on the handler ctx.
- `maki-lua/src/permission_view.rs` and `runtime.rs`: add `display` to
  `PermissionPromptViewRequest`; emit `req.display` as
  `{ effective_command = { text, spans, display_only = true }, workdir?,
  description?, rewritten?, metadata? }` only for layers with `session_read`,
  with existing redaction/warn-once.
- `maki-ui/src/components/permission_prompt.rs`, `app/agent_events.rs`,
  `app/permission_view.rs`: store the projection on the prompt request, pass it
  to the view request, and render effective command/workdir/description with
  the rewritten indicator in the built-in body (composing with
  `permission-prompt-core-body`).
- `plugins/bash/init.lua`: add `permission_display` computing `parse_cd_hint`
  and `rtk_rewrite` once with current config/output-mode conditions; handler
  consumes the cached projection when present and otherwise keeps the existing
  path; `permission_scopes` is unchanged.
- Docs: `site/docs/content/permissions/_index.md`,
  `site/docs/content/hooks/_index.md`, and generated Lua API docs for the new
  tool callback, view request field, and prompt display behavior
  (`just gen-docs` / `just gen-docs-check`).

## Risks / Trade-offs

- **Pre-approval rtk subprocess** → only prompted calls compute it, only when
  config/output mode allow rtk, under a bounded deadline with raw fallback; the
  hook is optional per tool.
- **Projection latency delays prompt open** → dedicated small timeout aligned
  with the rewrite budget, off the UI thread, and immediate raw fallback on
  expiry; tests cover the fallback prompt.
- **Timeout fallback can still diverge from execution** → accepted and
  documented: prompt shows authorized input while the handler performs the
  normal rewrite; whenever projection succeeds, execution uses the projected
  form.
- **Authorization leak through display data** → projection attached only after
  all permission checks and layers, absent from `permission.prompt` and scope/
  rule paths; contract tests diff scopes/rules/decisions with and without it.
- **Huge or malformed projection** → host validates and bounds strings/metadata,
  ignores unknown fields, and falls back to `None` on invalid data.
- **Stale or cross-request projection** → invocation-local cache, computed
  before event emission, per-request UI storage, and existing view generation
  checks; tests cover cancel, queue advance, and moved calls.
- **Redaction leak to unprivileged Lua views** → projection gated by
  `session_read` with warn-once, same as `input`/`scopes`; host built-in body
  remains user-facing.
- **Config changed while prompt is open** → execution uses the projected form
  the user reviewed; documented behavior only applies when a projection exists.
- **Additive serde compatibility** → defaulted/skipped field and `..` consumers;
  tests decode old payloads and verify ACP/SDK/print/headless ignore the field.

## Open Questions

None blocking v1. Whether non-bash tools should later add projection metadata
and whether ACP/SDK should surface the effective command can be decided later;
the additive field and optional hook leave room for both without changing this
change's specs or approach.
