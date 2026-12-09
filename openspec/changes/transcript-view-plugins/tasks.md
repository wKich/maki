# Tasks

## 1. Public API and provider store

- [x] 1.1 Add `maki.api.register_transcript_view` with name validation, plugin namespacing, queued commit, duplicate rejection, reload replacement, and unload removal; verify with tests for a valid `user.` name, a package name, an invalid name, a duplicate, reload, and unload.
- [x] 1.2 Add the row, context, and item types plus lazy Lua row conversion, absolute indices, `incremental`, and the documented metadata fields; verify with unit tests that a full and a suffix list map correctly and that reading one row does not materialize the rest.
- [x] 1.3 Add permission redaction for `session_read`; verify that without it content fields are absent while structural fields and metadata remain, that registration still succeeds, and that the warning fires once.
- [x] 1.4 Add layout dispatch in `maki-lua`: provider lookup, deadline, Buf snapshot extraction, nil decline, coverage/bounds/overlap validation, and `custom` rejection; verify with runtime tests for throw, timeout, invalid items, missing provider, and a valid group.
- [x] 1.5 Publish registered view names to the UI and keep them correct across load, `/reload`, and unload; verify with a reader test that names appear, disappear, and survive a same-name reload.
- [x] 1.6 Document the new API with `#[lua_fn]` comments and examples; run `just gen-docs` and verify `plugins/maki.d.luau` and `site/docs/content/lua-api/_index.md` contain the new function and fields.

## 2. UI request, item cache, and selection

- [x] 2.1 Build `TranscriptRow` snapshots from `DisplayMessage` in `maki-ui`, including kind, tool, status, running/failed, header, command, annotation, path, diff, lines, instructions, usage, timestamp, task end, and background; verify with mapping tests for user, assistant, thinking, tool, notice, and plugin-item rows.
- [x] 2.2 Add layout request state to `MessagesPanel`: suffix start selection at the first changed group, one request per frame, transcript generation, pending reply, and stale-reply drop; verify with tests that rapid events coalesce and an older reply cannot overwrite a newer layout.
- [x] 2.3 Map `message` and `group` items to segments, snapshot group Bufs, render gutters, reuse segments by item id, insert built-in rows on expansion, index hidden ranges for search, and anchor the summary on expand; verify with tests for expand, collapse, search, anchoring, and item reuse.
- [x] 2.4 Add all-or-nothing fallback: keep the previous valid layout while a request is in flight, fall back to the full transcript for a missing provider or a first-call failure, and disable a repeatedly failing provider; verify with tests for throw, timeout, invalid coverage, missing view, and unload.
- [x] 2.5 Add selection state and commands: `ui.transcript_view`, the legacy `ui.compact_transcript` alias, `/transcript` toggle/name/off/list, and the `transcript_toggle` built-in action; verify with app and command tests for startup, toggle, selection, missing view, subagent tabs, and no session-file persistence.
- [x] 2.6 Add `ui.transcript_view` to config docs and generated docs; run `just gen-docs-check` and verify the option and `/transcript` behavior are documented.
- [x] 2.7 Run `cargo check -p maki-ui --all-targets` and the targeted `maki-ui` message/app tests; verify they pass.

## 3. Bundled `maki.compact` provider

- [x] 3.1 Add `plugins/compact` as a built-in plugin with `session_read` in its `plugin.toml` and register the `maki.compact` view; verify the built-in loads and the provider name is published.
- [x] 3.2 Add a shared `plugins/lib/maki/transcript.lua` helper for foldability, category counts, singular/plural labels, status markers, live detail, `(+N)`, bash command selection, instruction dedupe, usage, and task-notice absorption; verify with Lua spec tests.
- [x] 3.3 Implement the provider against the public API and verify `plugins/compact/tests/spec.lua` covers counts, mixed activity, singular forms, running/failed/settled states, live detail, parallel tools, bash command fallback, instructions, usage, task notices, expanded marker, and live-thought claim.
- [x] 3.4 Register the compact spec in `maki-lua/tests/spec.rs`; verify `cargo nextest run -p maki-lua spec` passes.
- [x] 3.5 Add a parity test comparing `maki.compact` output with the Rust fold for the existing compact scenario matrix while both implementations exist; verify it passes before the default switches.
- [x] 3.6 Document the bundled provider and run `just gen-docs-check`; verify the plugin is listed and the docs match generated output.

## 4. Switch the default and remove the Rust fold

- [x] 4.1 Map `ui.compact_transcript = true` to the `maki.compact` provider after the parity gate; verify config and selection tests for the boolean, an explicit `ui.transcript_view`, and `none`.
- [x] 4.2 Remove `fold.rs` and fold-specific cache state now covered by the generic view cache; verify `cargo check -p maki-ui --all-targets` and `cargo nextest run -p maki-ui` pass.
- [x] 4.3 Replace the old compact-only tests with provider-path equivalents and verify the compact behavior matrix still passes through the Lua provider.
- [x] 4.4 Verify a missing or broken `maki.compact` provider falls back to the full transcript, not to the removed Rust implementation; add a test for the fallback.
- [x] 4.5 Update references to the Rust fold in docs and comments; run `just gen-docs-check` and verify no stale wording remains.

## 5. Integration verification

- [x] 5.1 Run `just ci` and verify fmt-check, lint, tests, generated docs, and machete all pass.
  - Note: run with the workspace toolchain (`RUSTUP_TOOLCHAIN=1.99.0`) and CI-pinned tools (just 1.59.0, stylua 2.6.0, ruff 0.17.2, ty 0.0.91, cargo-machete 0.10.1). fmt-check, lint, pylint, gen-docs-check and machete pass; 10533 of 10535 workspace tests pass. The two failures are environmental and pre-existing: `bash_cd_hint_steps_aside_for_arguments_that_are_not_plain_paths::test_case_4_plain_hint_still_applies` (macOS reports `/private/var` where the test expects `/var`) and `golden::every_golden_replays` (`mistral/usage.json`'s `reset_at` is normalized against the current UTC date). Neither touched file is part of this change; excluding those two names, all 10530 remaining tests pass. Also fixed the one real finding: a `stylua` formatting violation in `plugins/lib/maki/transcript.lua`.
- [x] 5.2 Smoke the TUI: select a custom view, expand/collapse, search inside a folded run, `/reload`, unload the active view, open a subagent tab, select a missing view, and run with `--no-plugins`; verify the bundled compact view still loads and the fallbacks behave as specified.
  - Note: driven in tmux against a restored session with the built binary and isolated XDG dirs. Verified: the bundled `maki.compact` folds to `● 1 command`; a click expands it (`−`, tool rows inline) and collapses it; `Ctrl+F` finds a bash command hidden inside the folded run; `/transcript user.smoke` selects an `init.lua`-registered custom view (`+ SMOKE fold`), expands/collapses, and survives `/reload`; deleting the registration and reloading falls back to the full transcript; `/transcript user.ghost` reports "not registered; showing the full transcript" and renders every row; `--no-plugins` publishes only `maki.compact` and it still folds. Subagent tabs are covered by `every_chat_follows_the_selection`, which asserts a task tab follows the same selection. `/reload` creates the provider eagerly and needs credentials (a dummy `ANTHROPIC_API_KEY` sufficed); startup without one still works.
- [x] 5.3 Verify headless and ACP behavior is unchanged: run the targeted headless/print and ACP tests and confirm no layout request is made.
  - Note: `cargo nextest run -p maki-acp` passed (220 tests). The workspace suite also passed every headless/print test. `request_transcript_layout` is only called from `MessagesPanel`, which headless and ACP never build.
- [x] 5.4 Check a long transcript: confirm requests are suffix-scoped, coalesced to one per frame, stale replies are dropped, and no full-transcript rebuild happens on every tool event; record the observation in the change notes.
  - Note: `a_new_row_requests_a_suffix_from_its_group` shows that appending a row to a covered group requests `ctx.start = 2` with two rows instead of a full layout, `rapid_events_coalesce_to_one_request` shows one request while one is in flight, and `a_stale_reply_cannot_overwrite_a_newer_layout` drops the older reply.
- [x] 5.5 Verify no provider request or session export differs between full mode, `maki.compact`, and a custom view; run the existing display-only tests.
  - Note: `compact_transcript_leaves_the_session_payload_unchanged` now compares `export().messages` across full, configured `maki.compact`, and a runtime `user.quiet` selection, and `the_selection_is_not_written_to_the_session` covers toggling it off again.

## Workflow follow-up

- Archive the change after review confirms the parity gate and the phase-4 removal are acceptable.
- Verify the archived specs and the generated docs reflect the final provider behavior.
