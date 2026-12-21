# Proposal

## Why

The permission prompt view added by `permission-prompt-views` still builds its
request separately in the UI and Lua from ad-hoc event fields. It cannot explain
why the user is being asked, has no shared tool display metadata or queue/trust
context, and its `session_read` redaction is per-field at one layer, so a
privileged inner layer's `prev` can still leak content to an outer layer that
lacks it. The temporary `Buf`, highlighting, invalidation, and failure logging
contracts are also only implied by tests.

The next three changes (`permission-prompt-core-body`,
`permission-prompt-plugin-kit`, `permission-prompt-effective-command`) all need
this same foundation: one normalized prompt model and a well-defined view
context, redaction, buffer, rendering, and failure contract.

## What Changes

- Add one normalized permission prompt model in `maki-agent`, built once from
  the permission check, input, and scopes, and project it to
  `AgentEvent::PermissionRequest` (additive serde fields), the UI prompt
  request, and the Lua view request. Keep existing fields (`scopes`,
  `allow_scopes`, `input`) and existing decision behavior unchanged.
- Include aligned scope/rule pairs, normalized content-gated tool facts
  (description, workdir, timeout, background, paths, ranges, diff blocks) and
  structured bash analysis (steps, pipelines, redirects, heredocs, complexity,
  forced flag) produced once outside the UI, a structured prompt cause derived
  from the existing policy without changing its decisions or order, optional
  display-only tool metadata (effective command and projection fields),
  session/task/subagent/queue/project-answer/trust fields, and a
  preview/highlight data model.
- Classify the prompt cause as no matching allow rule, outside-cwd where
  determinable, rule held or escaped (for example the plan-mode approval gate),
  plugin escalation, or forced/complex construct. The cause is informational
  only.
- Extend `ctx` with the theme generation and retain layout, expanded state, and
  reason. The host checks layer presence and skips Lua and precomputation when
  no layer exists. Do not add a Lua `has_layers` flag.
- Harden per-layer `session_read` redaction: gate every content field
  (`input`, `scopes`, `allow_scopes`, content-bearing reason text, previews, and
  highlighted or file-context data) per layer while keeping structural metadata.
  Build each layer's default/`prev` for that layer's grants so privileged inner
  content cannot leak outward through `prev`. Respect ceiling-limited layers,
  warn once per plugin, and cover redaction with tests.
- Define the temporary `Buf` contract for the synchronous view callback:
  creation and return work inside the request task scope, the returned buffer is
  converted to an immutable `SnapshotLine` snapshot, click/change callbacks and
  host commands do not transfer, temporary buffers are cleaned at scope end, and
  non-scratch creation does not claim the live tool slot.
- Pre-highlight or precompute the default body in the host using the
  `maki-highlight` cache and theme generation, return it from the default
  `prev`, re-request on theme changes, and keep synchronous callbacks free of
  async `maki.ui.highlight`. Large bodies may fall back to plain text.
- Make rendering non-blocking and invalidated deterministically: render the
  built-in or last valid body while in flight, skip Lua when no layers exist,
  coalesce per frame, run no Lua on repaint or scroll, drop stale replies, and
  track queue depth, project answer/trust, layer/permission revision, width,
  rows, expanded state, and theme in the view signature.
- Attribute failures to the failing layer in logs with slot, plugin, error, and
  fields; fall back to the built-in body for invalid returns (including non-`Buf`
  or unexpected function returns), throws, deadline expiry, and yields.
  Repeated failures are logged per generation without disabling layers unless
  existing conventions say otherwise.
- Add contract tests for pinned chrome while scrolling, expand/collapse, queue
  advance/reset, resize/theme, redaction including `prev` and cross-layer cases,
  no-layer behavior, stale replies, failure attribution, temporary `Buf` and
  handler isolation, and invalidation.

## Capabilities

### New Capabilities

- `permission-prompt-context`: the shared normalized permission prompt model
  and its projections, structured prompt cause, extended view context,
  per-layer redaction including `prev`, temporary buffer and highlighting
  contracts, invalidation/failure diagnostics, and the tests that pin them.

### Modified Capabilities

## Impact

- `maki-agent`: `types.rs` additive `PermissionRequest` fields and snapshot
  types; `permissions.rs` structured prompt cause/check metadata without changing
  policy order; `tools/registry.rs` and `agent/tool_dispatch.rs` display
  metadata and prompt construction.
- `maki-ui`: `components/permission_prompt.rs`, `app/agent_events.rs`, and
  `app/permission_view.rs` consume the shared model and extended context;
  invalidation signature and pre-highlighting.
- `maki-lua`: `permission_view.rs`, `runtime.rs`, `api/slot.rs`, `api/ui/mod.rs`,
  and `api/ui/buf.rs` for per-layer projection, `prev` isolation, temporary
  buffers, failure attribution, and view answering.
- `maki-highlight`: cache/theme-generation use for the pre-highlighted default
  body.
- Docs: generated Lua API reference for `maki.ui`/`ui.permission_prompt` and
  hand-written permissions and hooks docs for the new request/context fields,
  cause, redaction, temporary buffers, and failure behavior.
- No changes to permission decisions, rule recording, ACP/SDK/headless
  behavior, session files, or the existing `permission.prompt` decision slot.
  Effective-command rewrites are display-only and authorization-neutral.
