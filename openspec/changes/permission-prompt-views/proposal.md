# Proposal

## Why

Large tool calls—especially long shell commands—make the permission prompt taller
than the terminal. The prompt is a flat block of lines rendered from scroll
position zero and clamped to leave room for chat, so the bottom of the request and
the answer hints are clipped with no way to scroll or expand. The prompt is also
hardcoded in Rust, leaving no customization seam for users who want a different
presentation of the same request.

## What Changes

- Make the built-in permission prompt scrollable: pin the header and answer hints,
  scroll the request body, show overflow, and offer an expand/collapse view for
  long bodies.
- Add a display-only `ui.permission_prompt` host UI slot (defaulting to the
  built-in body) so Lua plugins can format the prompt body from the request.
- Expose read-only request metadata and layout context to that view, with content
  fields gated by `session_read` and redacted otherwise.
- Keep the prompt's decisions, rule recording, answer keys, confirm flow, deny
  editor, queueing, cancellation, keyboard ownership, scrolling, and panel layout
  in the host.
- Keep the existing `permission.prompt` decision slot unchanged and separate from
  presentation.

## Capabilities

### New Capabilities

- `permission-prompt-views`: scrollable/expandable permission prompt presentation,
  the `ui.permission_prompt` display slot, its request/context contract, content
  permission gating, fallback behavior, and the host-owned safety boundary.

### Modified Capabilities

## Impact

- `maki-ui`: `components/permission_prompt.rs` scroll/expand state and pinned
  chrome; `app/view.rs` and input handling for prompt keys; rendering/layout tests.
- `maki-lua`: `UI_PREFIX` slot declaration and dispatch for `ui.permission_prompt`,
  request/context conversion, permission gating, validation, and fallback.
- `maki-agent`: unchanged permission decision and rule-recording behavior; the
  existing `PermissionRequest` data is the source for the view, with content
  supplied only where permitted.
- Docs and generated Lua API reference for the slot and prompt behavior.
- No changes to ACP/SDK/headless permission semantics, session files, or the
  existing `permission.prompt` slot.
