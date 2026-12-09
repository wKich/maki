# Design

## Context

See `proposal.md` - Why. The compact transcript is currently Rust code in
`maki-ui/src/components/messages/` (`fold.rs`, `mod.rs`): `MessagesPanel` owns a
`compact` bool, computes fold plans, rebuilds summary segments, and routes
clicks, search, scroll, images, instructions, and streaming through its segment
cache. Tool rendering is already partly Lua: a tool's owning plugin supplies
`header` and `restore`, and `batch` can reuse another Lua tool's handles through
`maki.api.get_tool`. There is no seam for a third plugin to affect grouping or a
summary.

The UI and Lua host are separate threads. The UI sends non-blocking requests
through `maki-lua`'s `EventHandle` and receives snapshots through agent events;
theme generations already guard stale restore replies. Built-in plugins are
compiled in and still load under `--no-plugins`, while user plugins are skipped.

This design targets Ring 2 from the exploration: the plugin owns grouping and
the collapsed summary, the UI owns the transcript engine.

## Goals / Non-Goals

**Goals:**

- A stable public `maki.api.register_transcript_view` contract.
- Arbitrary contiguous grouping and arbitrary collapsed summary rendering.
- The bundled compact view becomes one provider and preserves current behavior.
- One implementation of expansion, search, scroll anchoring, selection, images,
  instructions, restore, and streaming.
- Display-only: no provider request, session file, headless, or ACP changes.

**Non-Goals:**

- Replacing an expanded tool call's body. That stays a separate tool render seam;
  the `custom` item kind is reserved for a later change.
- Provider-owned search, scroll, selection, expansion, or streaming.
- Reordering messages, interleaving rows, or arbitrary non-group rows.
- Async I/O or awaited helpers inside `layout`.
- Multiple active views or view layering.
- Per-session view selection.

## Decisions

### 1. View items, not a document model

`layout` returns a flat, ordered list of `message` and `group` items. A `message`
passes a row through to the built-in renderer. A `group` hides `first..last` and
supplies a summary Buf. The host inserts the hidden rows on expansion.

Alternatives:

- **Ring 1 (fold policy only):** the UI still chooses run boundaries; the plugin
  only says yes/no and renders a summary. Smaller, but cannot fold across text,
  user messages, or the UI's existing run boundaries. Rejected because it does
  not satisfy arbitrary grouping.
- **Ring 3 (full engine):** the plugin owns scroll, search, expansion, and
  streaming. Rejected because it duplicates hard-won behavior and turns every
  view into an engine.

### 2. Host owns expansion, interaction, and streaming

Clicking a group toggles UI-owned expansion state and re-runs layout for that
group's suffix. The host inserts the built-in rows for the range. Search indexes
the hidden range plus the summary body. The host anchors the summary and releases
the bottom pin. Streaming text and thinking remain host-owned; `live_thinking`
and `group.live` only let the provider claim the thought marker.

Rationale: these behaviors already work and are covered by tests. Keeping them
in one place preserves the `<500ms` interactions and makes every view consistent.

### 3. Public contract

```lua
maki.api.register_transcript_view({
  name = "quiet",
  incremental = true,
  layout = function(rows, ctx) ... end,
})
```

- The full name is namespaced by plugin; `init.lua` and its requires use
  `user.`; built-ins use `maki.`. Duplicate full names are rejected.
- Registration is queued and committed when the plugin finishes loading, then
  replaced on reload and removed on unload.
- `layout` is synchronous and pure. It returns nil to decline or items covering
  exactly the received rows. Unknown item kinds are invalid.
- Rows are lazy, 1-based, and expose metadata (`kind`, `tool`, `status`,
  `running`, `failed`, `header`, `command`, `annotation`, `path`, `diff`,
  `lines`, `instructions`, `usage`, `timestamp`, `task_end`, `background`), not
  full output bodies.
- `ctx` exposes `start`, `width`, `reason`, `live_thinking`, `session_id`,
  `task_id`, and `is_expanded(id)`. `width` excludes the gutter.

### 4. Incremental layout is opt-in

`incremental = true` lets the host pass a suffix starting at `ctx.start`; the
provider returns items for that suffix only and the host keeps the prefix. The
host may still request a full layout on load, resize, selection, theme change, or
a validation retry. Without the flag the host always passes the full transcript.

Alternatives:

- **Always full:** simpler contract, but O(n) row snapshots per tool event on
  long sessions.
- **Always suffix:** forces every provider to reason about boundaries and makes
  simple providers fragile.

The opt-in flag gives simple correctness and a performance path. The host
selects `ctx.start` at the first changed group's first row, so a group can never
span the prefix/suffix boundary.

### 5. Row snapshot is host-owned and lazy

The UI builds a `TranscriptRow` snapshot for the requested suffix and moves it to
the Lua thread. `rows[i]` materializes a Lua table on access, so a provider that
only reads the tail does not pay for the whole suffix. Full bodies are omitted:
a summary needs headers, commands, counts, annotations, paths, diff stats, and
usage, not output text.

Alternatives:

- **Pass full `DisplayMessage`:** leaks UI internals and copies large bodies.
- **Read `maki.session.messages` inside `layout`:** async, heavy, and mixes
  model history with display rows.

The row shape is additive; new fields can be added without breaking providers.

### 6. Permission redaction, not refusal

Registration is allowed without `session_read`. Without it, content fields
(`header`, `command`, `path`, `diff`, `instructions`) are redacted; structural
fields and metadata remain, and the host warns once per plugin. With
`session_read`, rows carry the content fields.

Rationale: a provider that only counts tools or groups by status is still useful,
and redaction matches how autocmd payloads behave. Refusing registration would
make the failure mode less discoverable.

### 7. Validation and fallback

The host validates item order, coverage, bounds, non-overlap, and group ids.
A throw, timeout, or invalid result is logged and never leaves a partial
transcript: keep the previous valid layout if there is one, otherwise render the
full transcript. A missing or unloaded active view falls back to full with a
warning. Repeated failures disable the view for the session.

Rationale: a plugin bug must not take down the chat. All-or-nothing fallback is
simpler than partial repair and matches the existing "decline" path.

### 8. Selection is app-wide and display-only

`ui.transcript_view` seeds the startup selection; `ui.compact_transcript` remains
the legacy alias for `maki.compact`. `/transcript` toggles, selects, lists, and
turns views off; `transcript_toggle` is the built-in action for Lua keymaps. The
selection applies to every chat, including subagent tabs, and is never written
to the session file.

Alternatives:

- **Per-session selection:** more flexible but conflicts with the current
  "compact applies to every chat" rule and adds state that is display-only.
- **Persisted selection:** turns a display preference into session-file content,
  violating the display-only invariant.

A provider can still decline per session by checking `ctx.session_id` or
`ctx.task_id` and returning nil.

### 9. Migration keeps one implementation per phase

Phase 1 keeps the Rust fold for `ui.compact_transcript = true`; the Lua provider
is selectable through `ui.transcript_view = "maki.compact"` or `/transcript`.
After the bundled provider passes the existing compact test matrix, the legacy
boolean maps to the Lua provider and the Rust fold is removed. Provider failure
then falls back to the full transcript, not to a hidden Rust compact.

Rollback: keep the Rust fold behind a compile-time or config flag until phase 3,
so a regression can switch back without reverting the API.

### 10. Bundled provider uses the public API

The bundled `maki.compact` view is a built-in plugin with `session_read`. It uses
the same `register_transcript_view` call and a shared helper module for
foldability, counts, markers, detail, usage, and task-notice absorption. This
dogfoods the API and gives users copyable reference code.

## Implementation Shape

- `maki-lua/src/api/transcript.rs`: provider store, registration, row/context/item
  conversion, layout invocation, validation, redaction.
- `maki-lua/src/runtime.rs`: layout request dispatch, deadline, provider lookup,
  reply with Buf snapshots.
- `maki-ui/src/components/messages/`: replace the `fold`-specific cache with a
  generic view cache; build row snapshots; map items to segments; reuse segments
  by item id; apply replies by transcript generation.
- `maki-ui/src/event_loop.rs` and `app/commands.rs`: active view state,
  `/transcript`, `transcript_toggle`, config updates.
- `maki-config`: `ui.transcript_view`.
- `plugins/compact`: bundled provider, helper, `plugin.toml`, spec tests.
- Docs: generated Lua API reference, plugins/config docs, transcript spec.

## Risks / Trade-offs

- **Full-layout cost** → opt-in suffix, lazy rows, coalesce requests to one per
  frame, drop stale replies by generation.
- **Provider latency** → keep the previous layout while a request is in flight;
  deadline per call; disable a repeatedly failing provider.
- **Provider bugs** → coverage/bounds validation and all-or-nothing fallback.
- **Theme and width drift** → named styles re-bake on theme change; `ctx.width`
  and a full re-layout on resize; inline colors are the provider's trade-off.
- **Search divergence** → the group range and summary body are both indexed;
  hidden row text remains searchable, as it is today.
- **Streaming thought edge cases** → the host keeps its fallback live summary;
  `live = true` only claims the thought when the last group is collapsed.
- **Two implementations during migration** → parity matrix covering grouping,
  counts, markers, detail, usage, task notices, width, and expansion before the
  Rust fold is removed.
- **Lua thread load** → layout is one request per frame and must not await; a
  slow provider loses to the deadline and falls back.

## Open Questions

- Should a later change give `custom` items access to tool output bodies, or
  should that remain the separate tool render seam?
- Should view selection become per-session or support layering after v1?
- Should `layout` ever allow awaited rendering helpers such as `maki.ui.markdown`
  and `maki.ui.highlight`, or stay synchronous permanently?
