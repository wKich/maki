# Tasks

## 1. Core prompt scrolling and expansion

- [x] 1.1 Split permission prompt lines into host-owned chrome (header, why, queue, notices, hints, deny editor) and a body region (scopes, allow scopes), with tests proving chrome stays fixed while only the body scrolls (`maki-ui` permission_prompt tests).
- [x] 1.2 Add per-request scroll offset and overflow indicator to the body viewport, reset on queue front changes, with tests for long and fitting bodies (`maki-ui` permission_prompt tests).
- [x] 1.3 Add collapsed/expanded body heights and the `e` toggle plus non-conflicting scroll keys (`j`/`k`, `PageUp`/`PageDown`, `Home`/`End`) in the normal prompt state, with tests that these keys never answer or cancel the prompt.
- [x] 1.4 Size the prompt body from the existing `max_bottom`/`MIN_CHAT_ROWS` floor in `app/view.rs` so expanded prompts never hide chat, with `maki-ui` app layout tests.
- [x] 1.5 Keep the deny editor and its caret pinned and visible while preserving its fixed input behavior, with permission prompt and app tests covering caret placement on overflowing prompts.

## 2. `ui.permission_prompt` Lua host slot

- [x] 2.1 Reserve and dispatch `ui.permission_prompt` as a host-owned slot whose default is the built-in body and whose layers use `function(prev, req, ctx)`, returning a styled `Buf` (or `{ body = Buf }`) or deferring with `nil`/`prev`, with `maki-lua` slot tests.
- [x] 2.2 Pass read-only request metadata and layout context (`width`, `available_rows`, `expanded`, reason) and build per-layer views so content fields are present only with `session_read`, redacted otherwise, with warning-once tests.
- [x] 2.3 Enforce synchronous bounded rendering with all-or-nothing fallback on throws, invalid results, deadline expiry, or awaited calls, and drop stale replies by request + layout generation, with tests for each failure mode.
- [x] 2.4 Document the `ui.permission_prompt` contract, request/context fields, redaction, fallback, and host-owned boundary in the generated Lua API reference and permissions/hooks docs, verified with `just gen-docs-check`.

## 3. UI-to-Lua integration

- [x] 3.1 Add the non-blocking UI event-handle request/reply path that skips Lua when `ui.permission_prompt` has no layers and builds a body snapshot reply, with integration tests.
- [x] 3.2 Request a fresh body on prompt open, resize, expand/collapse, and theme changes (coalesced per frame), render the built-in or last valid body while waiting, and apply only current-generation replies, with tests.
- [x] 3.3 Verify custom plugin bodies participate in host scrolling/expansion and fall back to the built-in body without blocking answers, with end-to-end UI/Lua tests.
- [x] 3.4 Verify permission prompt view customization does not alter ACP/SDK/headless permission behavior, session files, provider requests, or the existing `permission.prompt` decision slot, with existing/new contract tests.

## 4. Integration verification

- [x] 4.1 Run `just check`, `just lint`, and `just test` and confirm the permission prompt view, Lua slot, and UI integration tests pass with no warnings.
- [x] 4.2 Review the change against `specs/permission-prompt-views/spec.md` and confirm each requirement and scenario is covered by tests or documented behavior.

## Workflow follow-up

- Archive the change after review and verification.
