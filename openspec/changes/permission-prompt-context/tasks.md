# Tasks

## 1. Shared normalized prompt model and projections

- [x] 1.1 Define the shared normalized permission prompt model in `maki-agent` and add its fields to `AgentEvent::PermissionRequest` as additive defaulted fields while preserving existing `id`, `tool`, `scopes`, `reason`, and `input`; verify additive event serialization/decoding tests and existing permission event tests pass.
- [x] 1.2 Construct the model once where permission enforcement decides to prompt, from the permission check, input, and scopes, and project it to the UI prompt `Request` and the Lua permission view request; verify a projection test asserts the event, UI request, and Lua request expose the same identity, tool, input, scopes, and allow scopes.
- [x] 1.3 Add aligned scope-to-rule pairs, normalized content-gated tool facts (description, workdir, timeout, background, paths, ranges, diff blocks), structured bash analysis (ordered steps, pipelines, redirects, heredocs, complexity, forced flag) produced once outside the UI, optional display-only tool metadata (effective command field left for the sibling change), session/task/subagent/queue/project-answer/trust fields, and the preview/highlight data model to the model and projections; verify model field tests, parser-owner tests proving `maki-ui` does not parse shell, and that display metadata never changes permission decisions or recorded rules.
- [x] 1.4 Document the new shared request fields in the Lua API source doc comments (`maki-lua/src/api/ui/mod.rs`, `maki-lua/src/api/slot.rs`) and hooks docs; verify with `just gen-docs-check`.

## 2. Structured prompt cause

- [x] 2.1 Record per-scope prompt causes during the existing permission check without reordering checks: no matching allow rule, outside-cwd where determinable, rule held or escaped (including the plan-mode approval gate), plugin escalation, and forced or complex construct; verify tests cover each cause class and the least-specific fallback.
- [x] 2.2 Attach the structured cause to the shared model, permission event, UI request, and Lua view request while keeping free-form content-bearing reason text gated; verify projection tests and tests proving decisions, deny precedence, YOLO, plan-file auto-allow, and rule recording are unchanged with any cause present.

## 3. Extended context and no-layer skip

- [x] 3.1 Add `theme_generation` to the Lua view context alongside `width`, `available_rows`, `expanded`, and `reason`, sourced from the same generation used by the highlight cache; verify a Lua view test reads every context field and a theme change produces the `theme` reason with a new generation.
- [x] 3.2 Confirm the host checks layer presence before building a view request, pre-highlighting, or calling Lua, and that no `has_layers` field is added to the request or context; verify the no-layer event-handle test skips Lua and a Lua request-table test asserts the flag is absent.
- [x] 3.3 Document `ctx.theme_generation` and the no-layer behavior in the generated Lua API and hooks docs; verify with `just gen-docs-check`.

## 4. Per-layer redaction and `prev` attenuation

- [x] 4.1 Build each layer's view and default for its own grants and ceiling, gating every content field (`input`, `scopes`, `allow_scopes`, content-bearing reason text, previews, highlighted and file-context data) while keeping structural metadata; warn once per plugin; verify tests with and without `session_read`, ceiling-limited layers, content-bearing reason text, and preview/highlight placeholders.
- [x] 4.2 Implement downward content attenuation so every inner layer and the default run under the intersection of their own grants/ceiling and every outer layer's effective grants; verify cross-layer tests prove an unprivileged outer wrapping a privileged inner layer cannot receive content via `prev`, and a privileged outer wrapping an unprivileged inner layer stays limited by the producing layers while still seeing its own permitted request data.
- [x] 4.3 Document per-layer redaction, content-bearing reason handling, and the cross-layer `prev` policy in the Lua API and permissions/hooks docs; verify with `just gen-docs-check`.

## 5. Temporary `Buf` contract

- [x] 5.1 Make view-scope buffer creation temporary so non-scratch buffers do not claim or replace the live tool output slot, convert returned buffers to immutable `SnapshotLine` snapshots immediately at the reply boundary, and clean temporary buffers at request scope end; verify tests for scratch and non-scratch creation, mutation after return not changing the displayed body, live slot non-claim in a view versus normal tool task, and scope cleanup.
- [x] 5.2 Prevent click/change handlers registered on temporary buffers and host commands attempted from the sync view from transferring to the host, rejecting or making them inert with a log; verify handler isolation, host-command isolation, and prompt answerability tests.
- [x] 5.3 Document the temporary `Buf` contract, non-scratch behavior, handler/command isolation, and cleanup in the Lua API (`maki.ui.buf`, permission prompt body) and hooks docs; verify with `just gen-docs-check`.

## 6. Highlighted default body

- [x] 6.1 Pre-highlight or precompute the built-in default body when `ui.permission_prompt` is layered using the `maki-highlight` block cache and theme generation, return it from the default `prev` under effective grants, and skip precomputation without layers; verify highlighted default spans, cache reuse, redacted default behavior, and no-layer skip tests.
- [x] 6.2 Re-request and refresh highlighting on theme changes, keep synchronous callbacks free of async `maki.ui.highlight`, and fall back to plain snapshots over the large-body budget; verify theme refresh, synchronous callback contract, and large-body fallback tests.
- [x] 6.3 Document host-prepared highlighting, theme refresh, and large-body plain fallback in the Lua API and hooks docs; verify with `just gen-docs-check`.

## 7. Non-blocking updates and prompt interaction contracts

- [x] 7.1 Extend the view signature with request revision, queue depth, project answer/trust, layer and permission revisions, width, rows, expanded state, and theme; publish layer and permission revisions to the UI; coalesce requests per frame and run no Lua on repaint or scroll; verify tests for each signature field, in-frame coalescing, and zero Lua calls on repaint/scroll.
- [x] 7.2 Render the built-in or last valid body for the same request while a reply is in flight, drop stale replies by generation/request identity/signature/revision, clear custom bodies on no-layer, and reset scroll, expansion, and custom body on queue advance; verify stale-reply tests for queue advance, resize, theme, permission/layer revision, in-flight rendering, and queue reset.
- [x] 7.3 Pin existing prompt interaction contracts under the shared model with tests for chrome staying visible while scrolling, expand/collapse leaving the request unanswered, and deny editor remaining pinned; verify the `maki-ui` permission prompt and app layout tests pass.

## 8. Failure diagnostics and fallback policy

- [x] 8.1 Track the active layer during the synchronous chain and attribute failures with slot, plugin, error, and relevant fields for throws, invalid returns (including non-`Buf`, a table without a body, or a bare function), yields, and shared-deadline abandonment; verify failure tests assert fallback to the built-in body and log attribution, including naming the active layer on abandonment.
- [x] 8.2 Keep repeated failures logged per generation without disabling or circuit-breaking layers, keep the shared chain deadline unchanged, and keep the prompt answerable after failure; verify repeated-failure tests show every failed generation logged and the layer still eligible on later requests.
- [x] 8.3 Document the failure attribution, fallback, shared deadline, and repeated-failure behavior in the Lua API and hooks docs; verify with `just gen-docs-check`.

## 9. Integration verification

- [x] 9.1 Run `just check`, `just lint`, and `just test` and confirm the model, cause, redaction/cross-layer, context, temporary buffer, highlight, invalidation, failure, and prompt interaction tests pass with no warnings.
- [x] 9.2 Run `just gen-docs-check` and review the change against `specs/permission-prompt-context/spec.md` to confirm every requirement and scenario is covered by tests or documented behavior.

## Workflow follow-up

- Archive the change after review and verification.
