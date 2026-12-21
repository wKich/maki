# Tasks

## 1. Core body foundation, caching, and host wiring

- [x] 1.1 Add a block-structured core body module in `maki-ui` that consumes the shared normalized prompt model from `permission-prompt-context` and builds pure display blocks without shell parsing, file I/O, or network access; verify with fixture tests in the module and `cargo check -p maki-ui --all-targets`.
- [x] 1.2 Cache body blocks and layout by model revision, width, expanded state, and theme generation, prefer precomputed spans from the model, and make `metrics()` read the cache without rebuilding or highlighting; verify tests that count rebuilds, exercise theme invalidation, and assert precomputed spans are kept (`cargo nextest run -p maki-ui permission_body`).
- [x] 1.3 Wire the core blocks into `builtin_body`/`view_request` so the host viewport, chrome, scroll, expand, and `ui.permission_prompt` default snapshot use the new body; verify existing and new `permission_prompt.rs` tests for chrome, scroll, expand, queue, and answer keys plus the `maki-lua` `permission_view` tests pass.

## 2. Shared description normalization and fallbacks

- [x] 2.1 Implement one description normalizer in `maki-agent` covering non-empty trimmed text, rejection of the command and safe leading-`cd` tail, length capping with a marker, and fallback summaries for edit, multiedit, edit_lines, write, read, MCP, and webfetch; verify with a table-driven unit test matrix covering each case.
- [x] 2.2 Align `plugins/bash/init.lua` `description_of`/`parse_cd_hint` header handling and tool header validation with the shared description path so prompt and header text cannot diverge; verify with `maki-lua` plugin-host/real-plugin tests that a header and its normalized description agree on blank, restated, `cd`-tail, and overlong inputs.
- [x] 2.3 Render the normalized description and tool fallbacks in the core body, including the absent-description case; verify body tests assert the same text as the corresponding header for each fallback tool.

## 3. Bash command presentation

- [x] 3.1 Render bash commands with syntax highlighting from precomputed spans or `maki-highlight`, span-aware wrapping at `&&`, `||`, `;`, and `|` with a hanging indent, preserved quotes and heredocs, multiline line numbers, and line/byte counts; verify unit tests for operator wraps, quoted strings, heredoc bodies, multiline numbering, and totals.
- [x] 3.2 Split a safe leading `cd <dir> && <rest>` into a workdir row with the remaining command intact, and show explicit workdir, timeout, and background metadata; verify tests for implicit `cd`, explicit workdir, timeout, background, and a quoted/globbed `cd` that must not split.
- [x] 3.3 Make bash formatting degrade safely at narrow widths and on theme change without highlighting during measurement; verify narrow-width tests around the minimum prompt width and a cache test that a theme change refreshes highlighted spans.

## 4. Scope and rule presentation

- [x] 4.1 Deduplicate requested commands and generalized allow rules, hide rules that are exact or do not widen their scope, and show scope-to-rule mapping when generalization changes the scope; verify prompt-body tests for duplicate commands/rules, exact scopes, and mapped rules.
- [x] 4.2 Add a broad-rule classifier beside `generalized_scopes`/`is_universal_scope` in `maki-agent` and flag broad rules in the body, covering universal wildcards, `npm *`-style command wildcards, MCP wildcards, and directory subtrees such as `src/**`; verify classifier table tests and body flag tests.
- [x] 4.3 Ensure governance blocks (scopes, generalized rules, broad flags, warnings, escalation cause) are always materialized and never replaced by fold summaries or payload caps; verify tests across collapsed and expanded states and with oversized payloads present.

## 5. Tool-specific previews

- [x] 5.1 Render edit, multiedit, edit_lines, and write previews from normalized input only, with path, input-derived line range, `-`/`+` snippet diffs, append/replace/overwrite/new-file labels only when derivable, and honest snippet labeling that does not invent line numbers or file context; verify a preview matrix test for each tool plus a test that preview building makes no filesystem calls.
- [x] 5.2 Render MCP arguments as pretty key/value lines, webfetch URL with method and format, read path with requested range, and a bounded pretty-printed JSON fallback for unknown tools or shapes; verify a preview matrix test covering MCP nested arguments, webfetch defaults/overrides, read ranges, and generic JSON.

## 6. Syntax-derived effect and risk hints

- [x] 6.1 Derive advisory effect hints from the model's syntax facts for destructive verbs, redirects and file writes, network tools, privilege elevation such as `sudo`, subshell/command substitution, and loops, with wording that makes no safety claims and ignores model prose; verify positive cases, benign no-hint cases, prose-only danger descriptions, and tests that hints leave answer options and decisions unchanged.

## 7. Oversized input, caps, folds, and effective command

- [x] 7.1 Apply byte and line caps to command, heredoc, content, and generic JSON payloads before highlighting, diffing, or wrapping, expose a truncated flag plus total line and byte counts, and keep body/layout work bounded; verify huge command, heredoc, content, and JSON tests and a bounded-metrics assertion.
- [x] 7.2 Fold long payload previews into a compact summary such as `341 lines · expands` with separate bounded expanded limits, while leaving governance blocks unfurled; verify collapsed/expanded rendering tests and that caps still apply after expanding.
- [x] 7.3 Display the optional display-only effective command from `permission-prompt-effective-command` with a visible display-only label, fall back to the authorized input when absent, and keep scopes, risk hints, decisions, and saved rules based on authorized input; verify tests for present/absent effective command and unchanged authorization inputs.

## 8. Documentation

- [x] 8.1 Update the permission prompt behavior in `site/docs/content/permissions/_index.md` (and matching hooks/lua-api reference wording if needed) following `site/docs/AGENTS.md`, including scopes, descriptions, previews, hints, caps/folds, and effective-command display; verify with `just gen-docs-check` and no unrelated generated diffs.

## 9. Integration verification

- [x] 9.1 Run `just check`, `just lint`, and `just test` and confirm the new core-body, prompt, description, diff, scope, risk, cap, and effective-command tests pass with no warnings.
- [x] 9.2 Verify against `specs/permission-prompt-core-body/spec.md` that every requirement and scenario is covered, and confirm contract tests show no changes to ACP/SDK/headless prompts, session files, permission decisions, or the `permission.prompt` slot.

## Workflow follow-up

- Archive the change after review and verification.
