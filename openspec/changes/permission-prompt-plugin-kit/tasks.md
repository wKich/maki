# Tasks

## 1. Normalized request projection

- [x] 1.1 Project the shared normalized model onto `req` in `permission_view_request_table`: aligned `scope_rules`, `bash` structure (`steps`, `pipelines`, `redirects`, `heredocs`, `complexity`, `force`), tool fields (`description`, `workdir`, `timeout`, `background`, `paths`, `ranges`, `diff_blocks`), the `display` table (`effective_command = { text, spans, display_only = true }`, optional `workdir`, `description`, `rewritten`, `metadata`), and `default_body`, preserving all existing fields and omitting non-applicable fields; add `maki-lua` tests for aligned scope rules (including deduped `allow_scopes`), bash decomposition and simple commands, edit/write/read fields, display-only effective command, and non-bash applicability (`cargo nextest run -p maki-lua permission_view`).
- [x] 1.2 Verify the context change's theme generation plumbing reaches Lua as `ctx.theme_generation` alongside `width`, `available_rows`, `expanded`, and `reason`, without adding `has_layers`; add tests that theme changes advance `ctx.theme_generation`, `ctx` has no `has_layers`, and no-layer prompts skip Lua and preview precompute (`cargo nextest run -p maki-lua permission_view` and `cargo nextest run -p maki-ui permission`).
- [x] 1.3 Build per-layer request tables from the context change's redaction result so all new content fields, `default_body`, and `prev` content are absent without `session_read` while metadata and `ctx` remain; add tests for permitted, redacted, mixed permitted/redacted chains, warning-once, and `prev` non-disclosure.
- [x] 1.4 Update source doc comments for `req`/`ctx` fields, redaction, and theme generation in `maki-lua/src/api/ui/mod.rs` and `slot.rs`, and update the request field lists in `site/docs/content/hooks/_index.md` and `site/docs/content/permissions/_index.md` following `site/docs/AGENTS.md`; verify with `just gen-docs && just gen-docs-check`.

## 2. Synchronous diff helper and highlighted content

- [x] 2.1 Add synchronous `maki.ui.diff(before, after, opts?)` in `maki-lua/src/api/ui/mod.rs`, reusing `maki_agent::diff::compute_hunks`, mapping to `buf:line`-compatible spans with named theme diff styles, stable line-number gutters and gap lines, `line_numbers` and clamped `max_lines` options, input byte cap returning the error pair, and no yielding; add tests for output shape, emphasis/sign/gutter style names, options, caps, no-change, and `buf:lines` compatibility (`cargo nextest run -p maki-lua api::ui`).
- [x] 2.2 Verify host pre-highlighted content reaches views synchronously: `prev` and `req.default_body` carry the shared pre-highlighted default body with named styles, and `display.effective_command.spans`/preview spans are structured; add tests for composing a body without awaiting and theme re-bake on `reason = "theme"`. Document that `maki.ui.highlight` is async and unavailable in view callbacks, add the async-highlight/yield fallback test, and document `maki.ui.diff` plus the no-sync-highlight-helper decision in source docs and `hooks/_index.md`; verify with `just gen-docs && just gen-docs-check`.

## 3. File previews for edit, write, and read

- [x] 3.1 Implement bounded, best-effort preview precompute in the Lua runtime before the sync chain for `edit`, `write`, and `read` requests when a layer exists and `session_read` is permitted: shape `req.preview` with `kind`, `path`, `snapshot = true`, `truncated`, `lines`, and hunk/context data; cap lines/bytes with named constants, run reads off the Lua callback, omit on read failure, preview write new files as added lines, and skip reads entirely for redacted-only/no-layer chains; add tests for each tool, failure omission, truncation, gating, and no-layer/no-session_read skip (`cargo nextest run -p maki-lua permission_view`).
- [x] 3.2 Cache previews per prompt request identity/input fingerprint with bounded entries and eviction, reuse across resize/expand/collapse/theme, and recompute on a new request; add tests proving snapshot reuse, bounded cache behavior, stale-file snapshot labeling, and that preview data never changes scopes, rules, or decisions.
- [x] 3.3 Document preview fields, snapshot/TOCTOU semantics, redaction, and that view callbacks never await filesystem reads in source docs, `hooks/_index.md`, and `permissions/_index.md`; add a test that an async fs read in a callback yields and falls back to the built-in body; verify with `just gen-docs && just gen-docs-check`.

## 4. Temporary buffer ownership and failure contract

- [x] 4.1 Verify and document the temporary `Buf` contract from `permission-prompt-context` for plugin authors: view callbacks run in a temporary task scope, returned body lines are snapshotted before scope end, `scratch` and default buffers are both temporary with no live publication, `buf:on` handlers and extra reply fields/host commands are stripped, and buffers/handlers are cleared with the scope; add plugin-facing integration tests for retained-handle mutation, handler stripping, both buffer modes, and repeated view requests leaving no buffers (`cargo nextest run -p maki-lua permission_view` and `cargo nextest run -p maki-lua api::ui::buf`).
- [x] 4.2 Align and document plugin-visible failure behavior with the context change's per-layer diagnostics: nil/nothing defers to the inner chain, `prev` runs the chain once and is single-shot, invalid returns/throws/yields/deadline fall back to the built-in body with plugin/slot logging, repeated failures retry only on later view requests without disabling or unloading the layer; add tests for each case, including nil deferral with multiple layers and repeated failing layers, and update source docs plus hooks/permissions docs; verify with `just gen-docs && just gen-docs-check`.

## 5. Integration verification

- [x] 5.1 Run `just check`, `just lint`, `just test`, and `just gen-docs-check` and confirm permission view, diff helper, preview, buffer ownership, and failure tests pass with no warnings.
- [x] 5.2 Review the implementation against the sibling contracts (`permission-prompt-context`, `permission-prompt-core-body`, `permission-prompt-effective-command`) and `specs/permission-prompt-plugin-kit/spec.md`, confirming every requirement and scenario is covered by tests or documented behavior.
- [x] 5.3 Confirm the plugin kit remains display-only: permission decisions and rules, answer keys, confirmations, deny editing, queueing, ACP/SDK/headless output, session files, providers, and the `permission.prompt` slot are unchanged, using existing and new contract tests.

## Workflow follow-up

- Archive the change after review, sibling changes land, and verification passes.
