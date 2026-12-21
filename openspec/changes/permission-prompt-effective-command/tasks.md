# Tasks

## 1. Shared projection model and additive prompt data

- [x] 1.1 Add the shared `PromptProjection` type (effective command, workdir, description, rewritten indicator, bounded flat metadata) and an optional `display` field to the shared prompt model owned by `permission-prompt-context` and to `AgentEvent::PermissionRequest`, additively with serde defaults and skip-when-none; verify `maki-agent` tests decode payloads without `display` as `None` and round-trip populated projections.
- [x] 1.2 Add host-side projection bounds and validation (command/workdir/description length caps, flat metadata entry/key/value caps, unknown-field dropping, invalid result as `None`) with `maki-agent` unit tests covering valid, oversized, malformed, and unknown-key projections.
- [x] 1.3 Extend `ToolInvocation` in `maki-agent/src/tools/registry.rs` with optional `prompt_projection` defaulting to `None` and a per-invocation cache/storage used by `execute`; verify existing tool and dispatch tests compile and tools without the hook behave unchanged.
- [x] 1.4 Add additive-compatibility contract tests for non-TUI consumers: payloads missing `display` decode cleanly, and ACP, SDK, print, and headless permission paths ignore `display` with unchanged prompts, decisions, and output (`maki-acp`, `src/sdk_mode.rs`, `src/print.rs`, `maki-agent` tests).

## 2. Prompt-boundary projection and authorization isolation

- [x] 2.1 Wire an optional projection provider from `enforce_permission`/`gate` into `PermissionManager::enforce` and invoke it only after the final `NeedsPrompt` check and before `PermissionRequest` is emitted, raced with a dedicated `PROMPT_PROJECTION_TIMEOUT`, call cancel, and moved withdrawal, with structured warning logs; verify spy-projection tests show prompted calls compute once while allow-rule, builtin-default, plan-allow, YOLO, denied, `permission.prompt`-answered, and unattended calls skip projection.
- [x] 2.2 Implement and test fallback behavior for projection timeout, throw, invalid result, unsupported tool, cancel, and moved calls: the prompt is emitted with `display: None` (authorized input), remains answerable, and late results are ignored; verify tests in `maki-agent/src/permissions.rs` and `maki-agent/src/agent/tool_dispatch.rs` for each case.
- [x] 2.3 Add authorization contract tests proving projection is display-only: scopes, allow scopes, decisions, `permission.prompt` requests (without display data), session rules, and persisted rule files are identical with no projection, equal projection, and a projection that differs from the authorized input, including input-hook rewrites, escalations, and allow-session/always/deny answers; verify with `maki-agent` permission tests.
- [x] 2.4 Document the permission boundary in `site/docs/content/permissions/_index.md`: the prompt shows the effective command, workdir, and rewritten indicator when known, while scopes, rules, saved rules, and decisions use the authorized input; verify the documented behavior matches the tests added in 2.1-2.3.

## 3. Lua tool projection hook and execution reuse

- [x] 3.1 Add optional `permission_display` to `register_tool` in `maki-lua/src/api/tool.rs` with a read-only pre-permission ctx (config, output mode, workflow/audience, session/task identity, cancelled, and job APIs; no agent dispatch, deadline setting, background hooks, live UI mutation, or permission changes); verify `maki-lua` tests cover registration validation and ctx capability denials.
- [x] 3.2 Implement the spawned, deadline- and cancel-scoped runtime projection request, validate its result into `PromptProjection`, cache it on `LuaToolInvocation`, pass it into `CallTool`, and expose it read-only to the handler ctx only when cached; verify `maki-lua` tests cover successful cache reuse, absence fallback, late-reply drop, no cross-call leak, and no Lua request-loop stall.
- [x] 3.3 Document `permission_display` and the read-only handler projection accessor in the `maki-lua/src/api/tool.rs` doc comments used by docgen; verify the doc source covers return fields, validation/fallback, and authorization isolation, and is checked by `just gen-docs-check` in integration.

## 4. Bash effective-command projection and handler reuse

- [x] 4.1 Add `permission_display` to `plugins/bash/init.lua` computing `parse_cd_hint` and `rtk_rewrite` once under the same `config.rtk` and `output_mode != "full"` conditions as the handler, returning the effective command, workdir, description, and rewritten indicator; keep `permission_scopes` unchanged; verify real plugin tests in `maki-lua/tests/plugin_host.rs` for leading `cd` and explicit `workdir` inputs.
- [x] 4.2 Make the bash handler consume the cached projection when present (no second `parse_cd_hint` or `rtk_rewrite`) and keep its existing path when absent; verify tests using the rtk fixture pattern in `maki-lua/tests/programmatic_output.rs` assert the executed command equals the projected prompt command and rtk rewrite runs once for prompted calls while auto-allowed calls still rewrite normally.
- [x] 4.3 Add tests for bash projection fallbacks (timeout/failure, disabled rtk, full output mode) and prompt-time config change executing the projected form; verify with `maki-lua/tests/plugin_host.rs` and `maki-lua/tests/programmatic_output.rs` coverage.
- [x] 4.4 Update `site/docs/content/hooks/_index.md` for tool rewrite display projection (effective form shown when available, raw fallback, authorization unchanged) and verify the documented examples match the bash behavior.

## 5. TUI prompt display and Lua view exposure

- [x] 5.1 Store `display` on `PermissionPrompt` requests, pass it from `app/agent_events.rs`, include it in `PermissionPromptViewRequest`, and ensure the effective-command renderer from `permission-prompt-core-body` consumes it with the display-only label and raw fallback; keep scope/allow rows authorized; verify `maki-ui` wiring, queue advance, resize/expand, fallback, and unchanged answers/decisions.
- [x] 5.2 Add the additive `display` field to `maki-lua/src/permission_view.rs` requests and emit `req.display` as `{ effective_command = { text, spans, display_only = true }, workdir?, description?, rewritten?, metadata? }` only for layers holding `session_read` (withheld otherwise, `redacted = true`, warn once); verify `maki-lua` permission-view tests with and without `session_read` and redaction behavior.
- [x] 5.3 Add queue and stale-data tests: queued prompts retain distinct projections, answer/cancel discards the old projection, late Lua view replies do not replace the next request's body or projection, and cancelled/moved calls never execute a late projection; verify with `maki-ui` app tests and relevant `maki-lua`/`maki-agent` tests.
- [x] 5.4 Document `req.display` fields and `session_read` gating in the `maki-lua/src/api/ui/mod.rs` permission prompt body docs and `site/docs/content/hooks/_index.md`; verify the doc source is updated and checked by `just gen-docs-check` in integration.

## 6. Integration verification

- [x] 6.1 Run `just check`, `just lint`, and `just test` and confirm the new projection, fallback, authorization, bash, TUI, and Lua tests pass with no warnings.
- [x] 6.2 Run `just gen-docs-check` and confirm generated Lua API docs match the documented `permission_display`, handler projection accessor, and `req.display` fields.
- [x] 6.3 Review the implementation against `specs/permission-prompt-effective-command/spec.md` and confirm every requirement and scenario has test or documented coverage, with no changes to authorization/rule paths or other change directories.

## Workflow follow-up

- Archive the change after review and verification.
