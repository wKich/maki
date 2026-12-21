# Design

## Context

See `proposal.md` - Why.

The current prompt (`maki-ui/src/components/permission_prompt.rs`) owns the whole
request queue and renders one flat line list. `app/view.rs` clamps the bottom
panel to `inner.height - MIN_CHAT_ROWS`, and `view()` always renders with scroll
`(0, 0)`, so overflow silently drops the tail including the answer hints.

The UI and Lua host run on separate threads. `ui.plan_form` is the existing
precedent for a host-owned UI surface with a Lua presentation hook: the UI sends
a request through the Lua event handle and applies the reply with fallback if the
chain fails. The transcript view APIs establish the other relevant pattern: a
synchronous, pure layout callback; content gated by `session_read`; and the host
owning scrolling, expansion, selection, and streaming.

The existing `permission.prompt` slot is a decision seam, not a display seam: its
layers can return only one-shot `allow`/`deny`, run before the prompt, and do not
run for escalated calls or under YOLO. Presentation must stay separate.

## Goals / Non-Goals

**Goals:**

- Fix oversized prompts in core without depending on any plugin.
- Let Lua customize the prompt body only, with the host keeping the answer
  surface and interaction authoritative.
- Reuse the established synchronous-layout, timeout/fallback, and
  `session_read` redaction patterns.
- Keep all prompt state changes testable at the `PermissionPrompt` component and
  app event-loop level.

**Non-Goals:**

- Custom answer keys, confirm flows, or plugin-dispatched actions inside the
  prompt.
- Multiple named permission views or persistent view selection.
- Replacing the prompt's panel/float model with a plugin-owned window.
- Changing the decision/rule engine or non-TUI frontends.
- Exposing scroll state, screen coordinates, or per-frame rendering to Lua.

## Decisions

### 1. Host owns the shell, viewport, and scroll; plugin owns the body only

Split the prompt into host-owned chrome and a body region:

- **Chrome (host-owned, always visible):** frame/title, tool and subagent row,
  escalation `why` row, queue count, trust notices, answer/confirm/deny hints,
  and the deny-guidance editor.
- **Body (scrollable/expandable):** scope rows, generalized `allow` rows, and
  whatever a `ui.permission_prompt` layer returns instead.

The body viewport is rendered between the pinned chrome. Overflow shows a line
count/scroll indicator. The deny editor's caret row is computed inside the fixed
chrome, not through wrapped lines above it.

Why: the user must always see the tool, why they are being asked, and how to
answer. Letting a plugin control the whole frame could hide safety-critical
chrome or break the prompt on narrow terminals. The transcript view design made
the same split for scroll/search/expansion.

### 2. Core scrolling and expansion ship independently of Lua

`PermissionPrompt` gains per-request view state: body scroll offset and expanded
flag. Both reset when the front request leaves. In the normal state the host
handles scroll/expand keys that do not collide with answer keys:

- scroll: `j`/`k`, `PageUp`/`PageDown`, `Home`/`End`
- toggle: `e`

Confirm states keep their existing "any key cancels" behavior, and deny editing
keeps its text-input behavior; scroll/expand keys are not stolen there. Opening
the deny editor preserves the existing body offset and pins the editor.

The prompt has two body heights: a bounded collapsed preview (a constant such as
`COLLAPSED_BODY_ROWS`, chosen to leave chat visible on an 80x24 terminal) and an
expanded height sized to the prompt's existing `max_bottom`. If content exceeds
the current viewport, it scrolls; if content exceeds the collapsed preview or the
expanded state is active, the toggle hint appears. A body that fits the available
space shows no scroll or expand affordance.

Alternatives:

- **Make the whole prompt pane scroll:** hides hints and the tool header.
- **Always expand to `max_bottom`:** leaves chat nearly invisible on long requests
  and gives no compact default.
- **Only collapse/truncate with no scroll:** still loses the middle/end of a
  command the user must review.

### 3. One `ui.permission_prompt` host slot for body presentation

The host owns the reserved slot name `ui.permission_prompt`, following
`ui.plan_form`. Its default is the built-in body. Layers use the standard
`function(prev, req, ctx)` contract and return a styled `Buf` (or `{ body = Buf }`)
to replace the body, or nothing / `prev(req, ctx)` to defer. The default `prev`
returns a Buf snapshot of the built-in body so a layer may inspect and modify it;
the host itself still works with zero layers and without Lua.

`req` is read-only and contains the same meaningful fields the built-in body
uses: `tool`, `tool_id`, `input`, `scopes`, `reason`, `subagent_id`, `task_id`,
`session_id`, queue count, read-only `allow_scopes`, and project-answer/trust
mode. `ctx` carries `width` (body columns), `available_rows`, `expanded`, and the
layout reason (`open`, `resize`, `expand`, `collapse`, `theme`) so the view can
precompute wrapping or switch between summary and detail.

The host calls the chain only when at least one layer exists. It asks on request
open and when width/expansion/theme changes, debounced/coalesced per frame; no Lua
runs on ordinary repaint or scroll. While a reply for a request is in flight the
host renders the built-in body (or the last valid body for the same request) so
the prompt is never blank.

Alternatives:

- **Use `permission.prompt`:** mixes decision and presentation, cannot cover
  escalated calls, and would give display code approval authority.
- **Expose a full-window plugin renderer:** breaks keyboard ownership, queueing,
  and the terminal layout floor.
- **Named `register_permission_prompt` providers:** unnecessary for a transient
  surface; layering one slot covers formatting/composition without selection
  state. Selection can be added later if real providers need it.

### 4. View content is per-layer redacted by `session_read`

Each layer receives a request view built for its own grants. With
`session_read`, content fields (`input`, `scopes`) are present. Without it, those
fields are withheld/redacted and structural metadata remains; the host warns once
per plugin, matching transcript views and autocmds. Layering costs no tool-call
authority because the layer cannot answer or run anything; only content read is
permission-gated. A layer cannot mutate `req`, its own prompt state, or the
answer.

### 5. Synchronous, bounded callback with all-or-nothing fallback

The callback runs on the Lua thread through a request/reply path with a short
deadline and must not await. It returns a Buf snapshot, not callbacks or host
commands. Invalid values, throws, deadline expiry, or attempts to yield are logged
and cause the built-in body to be used for that request; repeated failures follow
the existing slot-failure conventions and never make the prompt unanswerable.
Stale replies are dropped by request identity plus width/expanded generation, so a
resize or queue advance cannot paint an older request's body.

Styling uses `Buf` spans and named theme styles so theme changes re-request the
view and inline colors remain the plugin's choice, as in transcript views.

### 6. The host keeps the entire decision and interaction boundary

The following stay unreachable from `ui.permission_prompt`:

- permission answers, rule generalization/saving, project trust changes;
- answer keys, confirmations, deny guidance editing, `<C-c>`, `<C-b>`, paste;
- queueing, subagent cancellation, prompt lifetime, and tool parking;
- keyboard ownership, panel sizing, viewport/scroll mechanics, focus;
- async work, other plugins' layers, or other UI owners.

The existing `permission.prompt` slot and its per-call authority remain untouched.

## Implementation Shape

- `maki-ui/src/components/permission_prompt.rs`: split line building into chrome
  and body; add per-request `scroll`, `expanded`, layout cache, overflow hints,
  and body viewport rendering; clamp/reset state on queue advance.
- `maki-ui/src/app/view.rs` and `app/mod.rs`: compute available body rows from the
  existing `max_bottom`, route only the new non-answer keys in normal state, and
  request view updates on open/resize/expand/theme.
- `maki-lua/src/api/slot.rs` and `runtime.rs` (or a small `permission` view
  module): register the reserved `ui.permission_prompt` host slot, request/reply
  dispatch, Buf snapshot conversion, per-layer redaction, deadline, validation,
  generation checks, and warnings.
- `maki-ui` event handle: a non-blocking permission-view request that mirrors the
  existing plan-form request path and exposes whether any layer is present.
- Docs: generated Lua API reference for `ui.permission_prompt` and prompt
  behavior in the permissions/hooks docs.

## Risks / Trade-offs

- **Lua thread latency** → short deadline, coalesce per frame, no per-frame
  callback, built-in body visible until a reply lands.
- **Huge custom bodies** → host measures/wraps and owns scroll/expand; a plugin
  cannot grow the panel beyond `max_bottom - chrome`.
- **Cursor/caret regressions in deny editing** → keep the editor in chrome and
  compute its caret from fixed rows; add layout and caret tests.
- **Stale replies after queue advance or resize** → drop by request + generation;
  reset scroll/expanded on queue front changes.
- **Redaction mistakes** → build request per layer from the same permission check
  used elsewhere; test with and without `session_read`.
- **Answer-key collisions** → fixed reserved key set and tests that scroll/expand
  keys never answer or cancel; confirm/deny modes remain untouched.
- **Theme changes** → re-request custom views with the theme reason, while named
  styles re-bake in the host renderer.

## Open Questions

None for v1. Named view selection and custom non-answer actions are intentionally
deferred until a concrete use case appears.
