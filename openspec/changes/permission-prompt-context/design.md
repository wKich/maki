# Design

## Context

See `proposal.md` - Why. The base change implemented:

- `AgentEvent::PermissionRequest { id, tool, scopes, reason, input }` in
  `maki-agent`;
- a UI-built `PermissionPromptViewRequest` in
  `maki-ui/src/components/permission_prompt.rs` and
  `maki-ui/src/app/permission_view.rs`;
- a Lua `permission_view.rs` request, per-layer `session_read` boolean, sync
  chain, `prev` default, and 500 ms shared deadline in
  `maki-lua/src/runtime.rs` and `maki-lua/src/api/slot.rs`;
- per-generation stale-reply checks and `permission_prompt_layered()` skip.

The gaps this foundation closes are structural rather than cosmetic:

- The UI and Lua each derive their own request shape, so the next three
  changes would otherwise duplicate scopes/rules, tool metadata, cause, and
  queue/trust context in two places.
- `prev` closes over the full host snapshot once and is shared by every layer,
  so a privileged inner layer can return content to an unprivileged outer
  layer through `prev`.
- `maki.ui.buf()` in the view task can create a live-slot buffer, and the
  contract for handlers, host commands, and cleanup is only implicit in the
  request-task scope.
- The default body is plain; plugins that want highlighted content must use
  async `maki.ui.highlight`, which the synchronous view callback forbids.
- Invalidation tracks only id, width, rows, expanded, and theme. Queue depth,
  project answer/trust, layer or grant changes, and layer failures are not
  first-class.

## Goals / Non-Goals

**Goals:**

- One shared normalized prompt model with one builder, projected to the
  event, UI, and Lua without re-deriving policy.
- Security-first per-layer redaction that stays sound across `prev`.
- Explicit temporary-buffer, pre-highlight, invalidation, and failure
  attribution contracts that the sibling changes can build on.
- Keep the host's prompt interaction and decision surface unchanged.

**Non-Goals:**

- Changing permission decisions, rule recording, policy order, or
  `permission.prompt`.
- Implementing the richer built-in body composition, plugin kit APIs, or
  effective-command rewrite logic (owned by the three sibling changes).
- Adding new plugin slots, named views, custom actions, or async view
  rendering.
- Retaining plugin `Buf` handlers, click routing, or host commands from the
  prompt view.

## Decisions

### 1. One normalized model in `maki-agent`, built at prompt time

Define the shared model in `maki-agent` (alongside the permission types) and
construct it once where `PermissionManager::enforce` decides to prompt. The
model owns:

- identity and core: request id, `ToolKey`, input, prompt scopes, allow scopes;
- aligned scope/rule pairs: each prompt scope, its generalized allow rule, and
  the matched or held rule reference when one exists;
- normalized content-gated tool facts (description, workdir, timeout,
  background, paths, ranges, diff blocks) and structured bash analysis
  (ordered steps, pipelines, redirects, heredocs, complexity, forced flag);
- structured cause and cause details;
- optional display-only tool metadata: description, workdir, timeout,
  background, and effective command;
- session identity and, when available at event time, task/subagent context;
- a preview/highlight data model;
- UI-supplied prompt context added without re-derivation: subagent id, task
  id, queue depth, project-answer mode, and project trust.

Shell and tool normalization is produced once at the tool/agent boundary (the
bash tool's existing tree-sitter facts or a shared parsing helper consumed
there; never in `maki-ui`) and stored as plain serializable fields, so the core
body and Lua layers read the same facts. Everything derived from input is
content and follows the same per-layer redaction as `input` and `scopes`.

`AgentEvent::PermissionRequest` keeps its existing `id`, `tool`, `scopes`,
`reason`, and `input` fields and gains the model as additive, defaulted fields.
UI-owned fields (queue depth, project answer/trust, task/subagent ids) are
filled by the app when it turns the event into its `Request`, not guessed by
the agent. The Lua view request is projected from the completed model, never
from a separate UI or Lua builder.

The effective command is an optional display-only field in this model. This
change wires and projects the field; the sibling
`permission-prompt-effective-command` change populates it. It never feeds
permission checks, scopes, or recorded rules.

Alternatives:

- **Build separate UI and Lua request structs:** simplest locally, but the
  fields will drift and cause/rule logic would be duplicated in three places.
- **Replace the existing event fields with one nested blob:** cleaner on
  paper, but breaks existing event consumers and the additive serde contract.
- **Merge UI state into the agent model before sending the event:** the agent
  does not own queue depth, project trust, or subagent identity, so this
  would duplicate UI state or lie to non-TUI frontends.

### 2. Cause is recorded during the existing check, never recomputed

Extend the prompt result of `PermissionManager::check_inner` with per-scope
diagnostic reasons captured while it already walks deny rules, approvals, the
plan gate, and defaults. Do not re-run the check, and do not alter rule order,
deny precedence, YOLO behavior, plan-file auto-allow, or default handling.

Cause classification, most specific first:

1. **Plugin escalation:** `enforce` was called with `ask`; `check_escalated`
   previously returned a forced prompt.
2. **Rule held or escaped:** an allow existed but `ApprovalGate` rejected it
   (for example an opaque MCP tool under plan mode with a standing approval),
   or a rule could not apply to the scope.
3. **Outside cwd where determinable:** a file-write tool scope normalizes to a
   path outside the working directory and no explicit allow covers it. Only
   classify when the scope is a path this policy can compare; do not guess for
   bash, URLs, or opaque MCP input.
4. **Forced or complex construct:** `force_prompt` was set by the tool or
   plugin permission scope computation, so allow rules were bypassed.
5. **No matching allow rule:** the default asks and no allow matched.

Each cause may carry structural detail such as the scope, matched/held rule
origin, or escalation reason. Free-form reason text remains available only to
layers that may read content (see decision 4). The cause is informational: it
is never consulted for a decision, telemetry source, or rule write.

Alternatives:

- **Infer the cause in the UI or Lua from scopes and allow scopes:** cannot
  distinguish a missing rule from a plan-gate hold or forced complex prompt,
  and drifts when policy changes.
- **Parse the denial/default strings:** fragile and never sees prompt-only
  state.
- **Re-run a diagnostic check:** doubles policy work and risks disagreeing
  with the decision that actually ran.

### 3. Context adds theme generation; layer presence stays host-side

`ctx` gains `theme_generation` alongside `width`, `available_rows`,
`expanded`, and `reason`. The generation comes from the same counter that
keys the highlight cache (`maki_highlight::theme_generation()` after a theme
set), so the host's highlighted snapshot and the request's invalidation agree.
The host checks `permission_prompt_layered()` before building a view request
or pre-highlighting anything. Without layers, the built-in prompt path runs
and Lua is never called.

No `has_layers` field is added to the Lua request or context. The host already
knows whether a layer exists; a Lua flag would be tautologically true whenever
a layer can observe it, could be stale during reload, and would add a field
that cannot affect plugin behavior.

Alternatives:

- **Expose `has_layers` to Lua:** offers no decision a layer cannot already
  make, and invites branches on host state.
- **Always build and highlight the view request:** adds work to every prompt,
  including stock installs with no layers.

### 4. Per-layer redaction attenuates inward through `prev`

Every layer gets a view built for its own grants and its ceiling. Without
`session_read`, all content fields are withheld or redacted: `input`, `scopes`,
`allow_scopes`, free-form content-bearing `reason` text, previews, and
highlighted or file-context data. Structural metadata remains: tool, request
id, session/task/subagent identity, queue depth, project answer/trust, layout
context, and the structured cause. The known fixed cause is separate from
free-form reason text, so the user still sees a reason category without
exposing command text. The host warns once per plugin, as today.

The cross-layer policy is security-first **downward content attenuation**:

- For a chain invocation, each inner layer (and the host default) runs under
  the intersection of its own grants/ceiling and the effective grants of every
  outer layer that will receive its result.
- Consequently, an unprivileged outer layer calling `prev` never receives a
  body produced under content permissions it lacks, even if a privileged
  inner layer sits below it. The inner layer is shown the redacted view for
  that invocation.
- A privileged outer layer still gets its own request content, and a fully
  privileged chain gets the full default. When an unprivileged inner layer
  sits below a privileged outer one, the body passed back through `prev` is
  limited by the grants of the layers that produced it; the outer layer can
  still format from its own permitted request data.

The default `prev` for each layer is built from the effective redacted model
(or the redacted built-in snapshot), not from a raw snapshot captured once at
chain entry. The host never passes a `SharedBuf` containing unredacted spans
to a layer; the snapshot conversion happens after the default is built for the
effective grants.

Alternatives:

- **Keep one shared redacted/full snapshot for the chain:** leaks when an
  unprivileged outer wraps a privileged inner layer.
- **Skip unprivileged outer layers:** silently changes which wrappers run and
  hides why their body is absent.
- **Redact spans after the fact:** arbitrary plugin text cannot be reliably
  classified as content or structure, so this is unsound.

### 5. Temporary `Buf` contract for the synchronous view

The view chain runs inside the request's task scope (`run_awaited` creates a
`TaskScope`). The contract is:

- A layer may create a `Buf` in that scope and return it or `{ body = Buf }`.
  Both scratch and non-scratch creation work from the plugin's perspective.
- While a view scope is active, a created `Buf` is temporary: non-scratch
  creation does not set the live tool output slot. The view never consumes or
  forwards a live slot.
- The host converts the returned body to an immutable `Vec<SnapshotLine>`
  snapshot immediately at the reply boundary. The host holds only the
  snapshot, not the `SharedBuf`, so later plugin mutations cannot change what
  renders.
- Click/change handlers registered on the temporary buffer do not transfer:
  they stay on the temporary `SharedBuf` and die with it. Host command APIs
  called from the view (UI actions, keymap changes, tool dispatch, window
  changes) are rejected or inert under the view scope and logged; the view
  has no command channel that reaches the host. Existing non-view task scopes
  keep their behavior.
- Temporary buffers and their tracked handlers are released when the request
  scope ends, through the existing `BufsClaim`/`BufferStore::clear` path.

Alternatives:

- **Require `{ scratch = true }` and reject non-scratch:** breaks simple plugin
  examples and turns a host ownership concern into a plugin error.
- **Show the returned `SharedBuf` live:** would carry handlers and live
  updates into the prompt viewport and make the body mutable after return.
- **Leak temporary buffers into the turn:** grows memory per view generation
  and can keep Lua closures alive past the prompt.

### 6. Host pre-highlights the default body

When layers exist, the host prepares the built-in default body before calling
Lua:

- The default composer produces `SnapshotLine`s with named theme styles and
  highlighted segments for command/code-like content, using
  `maki-highlight`'s block cache and its `theme_generation` key. The cache is
  width-independent, so resizes reuse it; a theme change invalidates it.
- The default `prev` returns that prepared snapshot, built under the effective
  grants from decision 4. A redacted chain receives a redacted structural
  default and no highlighted content.
- Theme changes bump the generation, enter the view signature, and re-request
  the view. Synchronous Lua callbacks receive already-prepared highlight data
  and never need async `maki.ui.highlight`.
- Bodies over a host budget (byte and line limits chosen in implementation)
  skip highlighting and return plain `SnapshotLine`s. Caching and budget
  fallback keep the synchronous callback bounded.

When no layer layers `ui.permission_prompt`, the host skips this
precomputation and renders the built-in path directly.

Alternatives:

- **Expose a synchronous highlight API to plugins:** duplicates the highlight
  cache, and `maki.ui.highlight` is intentionally async.
- **Let plugins call async highlight from the view:** forbidden by the
  synchronous bounded callback and would let a layer park the prompt.
- **Always highlight every body:** pays syntect cost on huge bodies for a
  transient prompt; the budget fallback bounds it.

### 7. Non-blocking invalidation with a complete signature

The host renders the built-in body or the last valid body for the same request
while a view reply is in flight. The view signature includes:

- front request identity and a request revision;
- queue depth;
- project answer mode and project trust;
- layer/slot revision and permission/grant revision;
- width, available rows, expanded state, and theme generation.

The layer revision is published by the slot store when layers are set,
removed, or reloaded; the permission revision covers grant and trust changes
that can change effective redaction. The UI subscribes to these revisions
through the Lua event handle and combines them in the signature.

Behaviour:

- Requests are evaluated once per frame and only when the signature differs
  from the last requested state; changes between frames coalesce.
- No request is sent while the same signature is pending. A changed signature
  starts a new generation and makes the old reply stale.
- Scroll and repaint do not change the signature, so they never run Lua.
- Replies are accepted only when generation, request identity, and current
  signature/revision still match; otherwise they are dropped.
- Without layers the host clears any custom body and skips Lua and
  precomputation.
- On queue advance, scroll, expansion, and the previous request's custom body
  reset for the new front request.

Alternatives:

- **Poll or request on every render tick:** wastes Lua time and can race
  replies.
- **Include scroll in the signature:** would call Lua on every scroll key.
- **Rely only on width/theme invalidation:** a new queue depth, trust change,
  or plugin reload would leave stale context or redaction on screen.

### 8. Failure attribution, shared deadline, and fallback policy

The sync chain keeps one shared 500 ms deadline and the host's derived answer
wait. While invoking layers, the chain records the active plugin/layer in a
cell so a shared-timeout abandonment can name the layer that held the chain.

Failure handling:

- `nil` defers. Calling `prev(req, ctx)` and returning its body is the normal
  deferral.
- A bare function return, non-`Buf` value, table without a `Buf` body, throw,
  yield/await, or deadline expiry is invalid for that view and falls back to
  the built-in body for the request.
- The host logs every failed view with slot, plugin (or active plugin when
  abandoned), error, returned type where relevant, request id/generation,
  layout reason, and width/rows. No error escapes to the prompt or the agent.
- Repeated failures are logged per generation. Layers are not disabled or
  put behind a circuit breaker; existing slot conventions skip layers only for
  missing permissions/ceilings, not for runtime failures. This behavior is
  documented so a broken plugin cannot silently disappear and so repeated
  warns remain diagnosable.

Alternatives:

- **Disable a layer after N failures:** would make behavior depend on hidden
  counter state and diverge from other slot failure handling.
- **Per-layer deadlines:** would change the existing shared chain budget and
  could let a chain of layers multiply the prompt wait.
- **Treat a returned function as deferral:** hides a contract error and can
  make a plugin appear to work when it is not returning a body.

## Implementation Shape

- `maki-agent/src/types.rs`: additive permission prompt model fields/types on
  `AgentEvent::PermissionRequest` and snapshot/preview placeholder types; all
  new serde fields defaulted.
- `maki-agent/src/permissions.rs`: construct the model during `enforce` and
  record cause/scope-rule diagnostics inside `check_inner` without changing
  decisions or order.
- `maki-agent/src/tools/registry.rs` and `maki-agent/src/agent/tool_dispatch.rs`:
  optional display metadata on the prompt path; the effective command field is
  wired but left for the sibling change to populate.
- `maki-ui/src/components/permission_prompt.rs`: consume the shared model for
  `Request`, expose aligned rules/cause/display metadata/context, and keep
  built-in body composition and pre-highlighting host-side.
- `maki-ui/src/app/agent_events.rs`: enrich the model with UI-owned
  subagent/task/session/queue/trust fields when pushing the prompt.
- `maki-ui/src/app/permission_view.rs`: extend the signature and revision
  subscription, coalesce per frame, retain last valid body for the same
  request, and drop stale replies.
- `maki-lua/src/permission_view.rs`: project the shared model and extended
  context, add downward attenuation and per-layer defaults, validate return
  values, and carry generation/revision data.
- `maki-lua/src/runtime.rs`: view task scope guards for temporary `Buf` and
  host commands, active-layer tracking for failure/abandonment logs, and
  pre-highlighted default passing.
- `maki-lua/src/api/slot.rs`: expose active layer and chain revision; keep the
  sync chain and single-shot `prev` semantics.
- `maki-lua/src/api/ui/mod.rs` and `maki-lua/src/api/ui/buf.rs`: view-scope
  buffer creation (no live-slot claim) and rejection/inert behavior for host
  commands and handlers under a view scope.
- `maki-highlight/src/lib.rs`: reuse `theme_generation` and the block cache
  for the default snapshot; add any lookup helper needed by the UI composer.
- Docs: generated Lua API from `maki-lua` doc comments plus hand-written
  `site/docs/content/permissions/_index.md` and
  `site/docs/content/hooks/_index.md` sections for the new request/context
  fields, cause, redaction/`prev` policy, temporary `Buf` contract,
  highlighting, and repeated-failure behavior. Run `just gen-docs` and
  `just gen-docs-check`.

## Verification Shape

Contract tests cover:

- model projections agree and additive event serde defaults hold;
- every cause class and unchanged decision/policy-order tests;
- per-layer and ceiling redaction, content-bearing reason, previews/highlight
  gating, and cross-layer `prev` leak attempts;
- no-layer skip, layer/permission revision, queue/trust/theme/resize
  invalidation, per-frame coalescing, and stale-reply drops;
- temporary `Buf` creation (scratch and non-scratch), snapshot immutability,
  handler/host-command isolation, live-slot non-claim, and scope cleanup;
- highlighted default, theme refresh, plain fallback for large bodies;
- failure attribution for throw, invalid/non-`Buf`/function return, yield,
  deadline abandonment naming the active layer, and repeated failures logged
  per generation;
- pinned chrome while scrolling, expand/collapse, and queue advance/reset.

## Risks / Trade-offs

- **Downward attenuation changes behavior for privileged outer layers over
  unprivileged inner layers:** the body passed through `prev` is limited by
  the inner layer. It is the chosen security-first policy; the outer layer
  still sees its own permitted request data. Document it clearly so plugin
  authors do not expect inner content through `prev`.
- **Event payload growth:** new model fields increase event size. Keep
  optional fields skipped when absent, bound preview and highlight data, and do
  not duplicate full tool input inside separate display fields.
- **Cause misclassification:** policy may add a new prompt path later.
  Default to the least-specific "no matching allow rule" cause, keep cause
  informational, and add a test when a new prompt source appears.
- **Redaction classification of reason text:** treating free-form reason as
  content-bearing may hide useful text from unprivileged layers. The
  structured cause preserves the reason category; only content text is
  withheld.
- **Highlight cost on prompt open:** cache by content and theme generation,
  only precompute when layered, and fall back to plain over the budget.
- **Layer revision scope:** a reload or grant change must bump a host-visible
  revision or redaction can go stale until another signature field changes.
  Keep the revision check atomic with the snapshot of layers used for the
  request.
- **Temporary buffer guard surface:** view-scope checks must not leak into
  normal tool tasks. Add tests for both a view task and a normal tool task
  creating a non-scratch buffer.

## Open Questions

None for v1. The cross-layer `prev` policy is resolved as downward content
attenuation above. If a future sibling change needs a privileged outer layer
to fetch a full host snapshot beneath an unprivileged inner layer, that should
be an explicit host-supplied snapshot API rather than widening `prev`.
