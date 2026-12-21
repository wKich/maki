# Design

## Context

See `proposal.md` - Why.

`ui.permission_prompt` and its host viewport ship at HEAD. The request today
(`maki-lua/src/permission_view.rs`, `runtime.rs` `permission_view_request_table`
and `permission_view_ctx_table`) exposes raw `input`, `scopes`, `allow_scopes`,
metadata, layout fields, and the built-in body snapshot. The chain is
synchronous with a 500 ms deadline, per-layer `session_read` gating, and
built-in fallback.

This change is the plugin-facing layer over four sibling capabilities:

- `permission-prompt-context` owns the shared normalized permission model in
  `maki-agent`, per-layer `session_read` redaction including `prev`,
  pre-highlighted/precomputed default body, invalidation, and failure
  diagnostics.
- `permission-prompt-core-body` owns the built-in renderer.
- `permission-prompt-effective-command` supplies the display-only effective
  command.
- `permission-prompt-views` owns the slot, viewport, host authority, and UI
  request/reply loop.

The plugin kit consumes those contracts. It does not add a second shell parser,
diff implementation, or authorization path in `maki-lua`.

## Goals / Non-Goals

**Goals:**

- Project the shared normalized model additively onto `req` and keep every
  existing field and `ctx` field compatible.
- Give sync views a bounded, theme-aware diff renderer and host-precomputed
  highlighted/preview spans so callbacks never reparse shell or await I/O.
- Keep previews and rendered spans display-only, bounded, cached per prompt
  request, and gated by `session_read`.
- Make temporary `Buf` ownership and view failure behavior explicit and tested
  from the plugin author's side.

**Non-Goals:**

- New prompt decisions, answer keys, confirmations, rule recording, queueing,
  or viewport behavior.
- Replacing `permission.prompt` or changing ACP/SDK/headless/session/provider
  behavior.
- A generic plugin-side shell parser or file reader in Lua.
- A generic synchronous syntax-highlight API in v1.
- Migrating built-in tool plugins (`edit`, `bash`, `write`, `read`) to use the
  new helpers in this change.

## Decisions

### 1. Additive Lua projection of the shared normalized model

`permission_view_request_table` projects the shared model without renaming or
dropping existing fields:

- `req.scope_rules`: array with one entry per `req.scopes` item in the same
  order. Each entry is `{ scope = string, rule = string }`, where `rule` is the
  generalized scope the prompt would record for that scope. This stays aligned
  even when `allow_scopes` deduplicates or omits rules that equal the scope.
- `req.bash`: for bash prompts, the shared bash structure:
  `steps = { { command, argv? }, ... }`, `pipelines`,
  `redirects = { { op, target, text }, ... }`,
  `heredocs = { { delimiter, body, text }, ... }`,
  `complexity = "simple" | "complex"`, and `force = boolean` (whether the
  prompt was forced because analysis was complex or unavailable). Order and
  text match the shared model and command.
- Tool fields, flat on `req` and nil when not applicable:
  `description`, `workdir`, `timeout`, `background` for bash; `paths`,
  `ranges = { { start_line, end_line }, ... }`, and
  `diff_blocks = { { path?, before, after, start_line? }, ... }` for file
  tools.
- `req.display`: additive table `{ effective_command = { text, spans,
  display_only = true }, workdir?, description?, rewritten?, metadata? }`
  when the shared model / effective-command change supplies it. `spans` are
  `buf:line`-compatible pre-highlighted spans. It never replaces
  `req.input.command`, `req.scopes`, or `req.scope_rules`.
- `req.default_body`: `buf:line`-compatible lines for the pre-highlighted
  built-in body from the shared model.
- `req.preview`: host-precomputed file preview from decision 3, nil when not
  applicable or omitted.

`ctx` keeps `width`, `available_rows`, `expanded`, and `reason` and adds
`theme_generation`, the monotonic theme generation from the UI (plumbed by the
context change). No `has_layers` Lua flag is added: the host already checks layer
presence to skip Lua and precompute when no layer exists, and a flag in `ctx`
would only restate the precondition for receiving the callback. Theme changes
already re-request with reason `"theme"` and a new generation;
`ctx.theme_generation` lets a view key theme-dependent caches without waiting
for another callback shape.

All content fields above, plus `prev`/`default_body` content, are built per
layer from the context change's redaction result. A layer without
`session_read` sees structural metadata, `redacted = true`, nil content fields,
and no gated content via `prev`. A mixed chain builds permitted and redacted
`req` tables independently; the shared preview is only attached to permitted
layers.

Alternative: expose only raw normalized JSON under one `req.data` key. It is
less discoverable, forces plugins to know Rust-shaped names, and makes additive
compatibility harder. Flat additive keys preserve existing docs and examples.

### 2. Synchronous diff helper `maki.ui.diff(before, after, opts?)`

Add a synchronous Lua function next to the existing UI text helpers:

```
local lines = maki.ui.diff(before, after, opts?)
```

- Returns a sequence of `buf:line`-compatible lines, so
  `body:lines(maki.ui.diff(a, b))` works directly.
- Reuses `maki_agent::diff::compute_hunks` (single source of truth for hunks,
  emphasis, and ordering) and maps `DiffLine`/`DiffSpan` to spans with named
  theme styles: `diff_old`, `diff_new`, `diff_old_emphasis`,
  `diff_new_emphasis`, `diff_old_sign`, `diff_new_sign`, `diff_line_nr`,
  `diff_old_line_nr`, and `diff_new_line_nr`. Named styles re-bake on theme
  changes, matching transcript/tool rendering.
- Adds the line-number gutter on unchanged/removed lines and blank gutter +
  `+` on added lines, matching `code_view` diff rendering. Hunks are separated
  by the same dim ellipsis gap line.
- `opts`:
  - `line_numbers` (boolean, default `true`): omit the gutter when false.
  - `max_lines` (integer, default `DIFF_DEFAULT_MAX_LINES`, clamped to
    `1..=DIFF_HARD_MAX_LINES`): cap emitted lines.
- Inputs exceeding `DIFF_MAX_INPUT_BYTES` return `nil, err` (the runtime error
  pair), matching the API convention for fallible operations; wrong argument
  types throw as programmer errors. `max_lines` truncation appends a single dim
  omission line and never yields.
- No syntax highlighting inside the helper: it is synchronous and bounded, and
  the host already supplies pre-highlighted spans where normalized content
  needs them. There is no separate preview helper in v1; `maki.ui.diff` plus
  `req.diff_blocks`, `req.preview`, and `req.default_body` cover composition.

Alternatives:

- **Diff in Lua:** duplicates hunk/emphasis semantics and adds CPU to the
  shared Lua thread inside a 500 ms budget.
- **Async helper:** impossible in a view callback; calling it would yield and
  fall back.
- **Return a `Buf`:** couples the helper to temporary buffer ownership and
  prevents callers from composing lines with their own spans.

### 3. Bounded, cached, best-effort file previews

For `edit`, `write`, and `read` prompts, when at least one layer exists and at
least one layer holds `session_read` (and its ceiling permits it), the host
precomputes a read-only preview before invoking the synchronous chain:

- Source of truth for what to preview: the shared normalized tool fields
  (paths, ranges, diff blocks, write content). Preview shape:
  `req.preview = { kind, path, snapshot = true, truncated, lines, hunks?,
  context? }`.
  - `lines`: `buf:line`-compatible pre-styled lines, using core diff/line
    styles and line-number gutters; ready for direct use.
  - `hunks`: structured core hunk data for edit/write custom renderers.
  - `context`: line window/range data for read custom renderers.
- Execution path: in the Lua runtime's permission view request handler, async
  and before the chain's synchronous invocation. File reads run on the
  blocking pool (like `maki-lua` fs helpers), bounded by named constants
  (`PREVIEW_MAX_LINES`, `PREVIEW_MAX_BYTES`) and a precompute deadline inside
  the view request's budget. The Lua callback only receives already-built
  tables.
- Gating: precompute runs only when a permitted layer exists. Redacted-only
  chains skip the read entirely and receive `preview = nil`. The preview is
  attached only to permitted per-layer `req` tables.
- Failure omission: missing file (except write's new-file case), read error,
  non-UTF8, or timeout omits `preview` (nil), logs at debug/warn without the
  file contents, and never fails the view. Exceeding caps truncates and sets
  `truncated = true`; write of a new file previews as added lines rather than
  failure.
- Cache: runtime-side, keyed by prompt request identity plus a fingerprint of
  tool and input, bounded to a small number of entries
  (`PREVIEW_CACHE_ENTRIES`) with the oldest evicted. Resize, expand, collapse,
  and theme re-requests reuse the same snapshot. A queued prompt with a new
  identity/input recomputes. Entries are dropped as prompts leave/advance.
- Snapshot semantics and risk: the preview is a point-in-time read labelled
  `snapshot = true`. The file can change after preview and before the tool
  runs (TOCTOU); the preview is never used for authorization, scope matching,
  rule recording, or validation, and the permission decision uses the real
  tool call. Docs call out staleness and that plugins must not present preview
  as proof of the write.
- Sync callbacks never await filesystem reads: documented in the Lua API and
  hooks docs. A callback that tries yields and falls back to the built-in body.

Alternatives:

- **Let plugins read files in the callback:** forbidden by the sync 500 ms
  contract and duplicates fs gating; rejected.
- **Precompute for every prompt on the agent side:** wastes I/O on stock
  installs and redacted chains; rejected.
- **Read synchronously on the UI thread:** stalls the event loop; rejected.
- **No preview data, only raw paths/ranges:** forces plugins to fail or omit
  useful previews for edit/write/read; the bounded host snapshot is the
  conservative default.

### 4. Host pre-highlighting; no generic sync highlight API

Highlighting stays host-precomputed from the shared model:

- `prev(req, ctx)` returns the context change's pre-highlighted default body;
  `req.default_body` exposes the same lines as structured buf-compatible spans.
- `req.display.effective_command.spans` and `req.preview.lines` carry
  pre-highlighted spans.
- Spans use named theme styles or theme-bound syntax colors, so a theme change
  re-requests with `reason = "theme"` and `ctx.theme_generation` advances while
  the host re-bakes styles.

`maki.ui.highlight` remains async. Calling it in a view callback yields and
fails the view, falling back to the built-in body. This change does not add a
generic synchronous highlight helper: syntax highlighting can exceed the
500 ms view budget and block the single shared Lua thread, while normalized
content already arrives highlighted. Custom plugin-authored text uses plain or
named-style spans. If a real need appears later, a capped sync helper with its
own byte/line budget and off-thread precompute can be added as a separate
change.

Alternative: add `maki.ui.highlight_sync` with tight caps now. Rejected for v1
because it adds a second highlight path and thread-budget risk without a
consumer beyond what host precompute covers.

### 5. Temporary `Buf` ownership contract

The view chain already runs through `run_awaited`, which creates a temporary
`TaskScope` and drops it when the request finishes. `BufferStore` clearing on
scope drop is the cleanup mechanism (`BufsClaim::drop` / `TaskScope`); the
contract makes that observable and tested:

- Every view request runs in its own temporary task scope with the view
  deadline. Buffers created by `maki.ui.buf` belong to that task's
  `BufferStore`.
- On return, the host snapshots the resolved body's `SnapshotLine` vector
  (deep copy) before sending the reply. The prompt owns the snapshot; later
  Lua mutations through a retained `BufHandle` cannot change it.
- `scratch = true` and default `maki.ui.buf()` are both temporary here. The
  view task never publishes a live buffer, so the scratch flag only affects the
  task's live slot lookup, not the prompt. Docs recommend `scratch = true` as
  the intended shape.
- Only the body lines are taken from a reply: `Buf` or `{ body = Buf }`.
  Additional fields such as handlers or host command descriptors are ignored.
  `buf:on("click" | "change", ...)` registrations are tracked on the task's
  `BufferStore`, never attached to the prompt, and cleared with the task scope
  (`HandlerSlot::clear`), breaking Lua GC cycles.
- The task scope drop clears all buffers and slots, so repeated view requests
  do not accumulate buffers or handlers. A plugin retaining a `BufHandle`
  across requests gets a detached buffer that no host surface reads.

Risks: a callback may spawn a task that keeps a handle alive; snapshotting
before scope end plus handler clearing prevents host impact. A callback could
call UI actions with side effects; host action authority remains the existing
plugin permission model, and the prompt body path itself does not execute
returned commands or handlers.

### 6. Plugin-visible failure and defer semantics

Per-layer failure fallback/logging mechanics and diagnostics are owned by
`permission-prompt-context`; this change defines what plugins observe and makes
the docs/tests match, aligning the synchronous chain with the documented
contract where needed:

- **Defer:** returning nothing/`nil` defers to the next inner layer/default;
  returning `prev(req, ctx)` continues the chain explicitly. The synchronous
  chain must treat nil like the async chain's `PrevState::Armed` path so a
  deferring layer does not skip inner layers.
- **`prev`:** fresh and single-shot per layer; calling it twice or after the
  layer returns throws in that layer. `prev` runs the rest of the chain once.
- **Invalid results / throws / yields / deadline:** the view request uses the
  built-in body; the host logs with slot and plugin context; the prompt stays
  answerable. A layer that called `prev` before failing follows the existing
  chain unwind rules (inner result may be used where the chain allows it, else
  built-in fallback).
- **Repeated failures:** the layer stays registered; every new view request
  tries again, logs failure, and falls back to the built-in body. There is no
  per-frame retry loop (requests only follow open/resize/expand/theme), and
  failures never disable the layer or other layers.
- **Redaction warning:** once per plugin per slot for missing `session_read`,
  existing `warn_plugin_once` behavior; content fields are simply absent.

### 7. Documentation and generated API

- Source doc comments: `maki.ui.diff` and its options/bounds/error pair,
  `maki.ui.highlight` note that it is async and not usable in sync view
  callbacks, and the `ui.permission_prompt` slot docs in `slot.rs` /
  `api/ui/mod.rs` describing new `req`/`ctx` fields, gating, preview
  snapshot/staleness, temporary buffers, and failure semantics.
- Hand-written docs: `site/docs/content/hooks/_index.md` permission prompt body
  section and `site/docs/content/permissions/_index.md` prompt section,
  following `site/docs/AGENTS.md` style.
- Run `just gen-docs` for generated lua-api docs and verify with
  `just gen-docs-check`.

## Implementation Shape

- `maki-agent`: consume the shared normalized permissions model and effective
  command from sibling changes; reuse `diff::compute_hunks`. No new permission
  decision or authority code.
- `maki-lua/src/permission_view.rs` / `runtime.rs`: extend the view request and
  per-layer request/context tables with the additive fields and
  `ctx.theme_generation` (from the context change); add bounded preview
  precompute, per-request cache, gating, failure omission, and snapshot/logging;
  keep the chain synchronous and deadline-bound.
- `maki-lua/src/api/ui/mod.rs`: register `maki.ui.diff` with a synchronous
  `#[lua_fn]`, conversion helpers to `buf:line`-compatible tables, input caps,
  and named-theme-style mapping; update `highlight` docs.
- `maki-lua/src/api/ui/buf.rs`: reuse `buf_from_reply` / snapshotting; ensure
  view reply takes only body lines and tests cover retained handles, handlers,
  and scratch/default cleanup. No new Buf methods unless a small internal
  snapshot helper is extracted.
- `maki-lua/src/api/slot.rs`: if needed, align synchronous chain nil deferral
  and failure diagnostics with the documented contract; update
  `set_slot`/`declare_slot` docs for `ui.permission_prompt`.
- `maki-ui/src/components/permission_prompt.rs` / `app/permission_view.rs`:
  carry theme generation into the request; no new interaction or layout
  behavior. Requests and stale-reply generation handling stay as shipped.
- Tests: `maki-lua` permission view tests (req fields/scope_rules/bash/tool
  fields/effective command/redaction incl prev/ctx.theme_generation), diff helper tests
  (shape, styles, options, caps, no-change, buf compatibility), runtime/UI
  precompute tests (gating, cache, failure omission, truncation, no-layer skip,
  snapshot/TOCTOU labeling), buffer ownership tests (snapshot isolation,
  handlers/extra fields stripped, scratch/default cleanup, repeated views), and
  slot integration tests (nil defer, prev single-shot, invalid/throw/timeout,
  repeated failures, answerability). Docs checked with `just gen-docs-check`.

## Risks / Trade-offs

- **Lua thread and 500 ms budget** → diff helper and preview precompute are
  bounded, precompute runs before the sync callback, and no syntax highlighting
  runs in callbacks; cap inputs/outputs and cache snapshots.
- **Shared Lua heap** → preview copies into Lua tables are bounded by
  `PREVIEW_MAX_LINES`/`PREVIEW_MAX_BYTES` and cache entries are bounded.
- **Stale preview / TOCTOU** → label as snapshot, never authorize, document
  that the real scopes and rules decide; invalidate only by request identity /
  input, not a fresh read per resize.
- **Redaction mistakes** → build per-layer `req` from the context change's
  permission decision, gate `preview`, `default_body`, and `prev`, test mixed
  permitted/redacted chains and warning-once.
- **Sync chain nil/prev divergence** → align `run_host_chain_sync_with` with
  the documented nil-defer and single-shot `prev` semantics, with tests; leave
  per-layer logging/diagnostics ownership in the context change.
- **Buffer cycles and retained handles** → snapshot lines before task scope
  drop, clear `HandlerSlot` registrations, test retained handle mutation and
  repeated views.
- **Theme styles** → emit named styles or theme-bound syntax colors;
  `ctx.theme_generation` drives re-request on theme change; named styles and
  syntax colors re-bake in the host renderer.
- **Docs drift** → update source doc comments and hand-written docs together,
  enforce `just gen-docs-check`.

## Migration Plan

Additive only; no session, serde, config, or permission-decision migration.
Land after the sibling changes (`permission-prompt-context`,
`permission-prompt-core-body`, `permission-prompt-effective-command`) so the
shared normalized model and highlighted default body types exist; if
implemented in parallel, develop against their agreed model types and keep the
Lua projection additive. Rollback is reverting the plugin-kit changes in
`maki-lua` and docs; existing `ui.permission_prompt` layers keep working
without the new fields.

## Open Questions

- Whether a future change should expose configurable preview caps or adopt
  `maki.ui.diff` in built-in tool plugins' prompt views. Neither blocks this
  change or the spec contract.
- Whether a capped synchronous highlight helper is worth adding later if
  plugin-authored text needs syntax coloring beyond host-precomputed spans.
  Deferred; host precompute covers normalized content in v1.
