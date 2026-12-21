# Proposal

## Why

The permission prompt can now scroll and take Lua bodies, but its built-in body
still shows only raw scope lines. A long shell command, a file edit, or an MCP
call gives the user no layout or effect context to decide on, and every custom
plugin view would otherwise rebuild the same parsing and formatting. The core
body should be a clear, honest default that consumes the shared prompt model.

## What Changes

- Build the built-in body from the shared normalized permission prompt model
  (`permission-prompt-context`): structured cause and context, per-layer
  redaction, pre-highlighted or precomputed body spans, and theme/layout
  invalidation. Keep the viewport, chrome, wrapping, scrolling, and expansion
  host-owned. No shell parsing in `maki-ui`.
- Validate command descriptions in one place shared with tool header validation.
  Normalize to non-empty, trimmed, length-capped text that is not the command or
  the leading-`cd` tail, and derive fallback descriptions for tools without one
  (edit, multiedit, edit_lines, write, read, MCP, webfetch).
- Format bash requests with syntax highlighting, operator-aware wrapping, and
  preserved quotes and heredocs. Show line numbers for multiline scripts,
  line/byte counts, a separated leading `cd ... &&` workdir row, and explicit
  workdir/timeout/background metadata.
- Present scopes and rules without repetition: dedupe commands and generalized
  rules, hide exact/no-widening rules, flag broad rules, and show scope-to-rule
  mapping. Scopes, rules, and warnings never fold.
- Render tool-specific previews from normalized input without file I/O:
  edit/multiedit/edit_lines/write diffs, MCP pretty key/value args, webfetch
  URL/method/format, read path/range, and a generic JSON fallback. Snippet
  diffs stay honestly labeled; real file context is the plugin kit's job.
- Add conservative effect/risk hints derived from command syntax with advisory
  wording and no safety claims.
- Cap oversized commands, heredocs, and content payloads with a truncated flag
  and total line/byte counts. Fold long bodies into compact summaries with
  expanded limits, and never fold governance fields.
- Display the display-only effective command from
  `permission-prompt-effective-command` when present, falling back to the
  authorized input, with the display-only distinction visible to the user.

## Capabilities

### New Capabilities

- `permission-prompt-core-body`: the built-in/default permission prompt body,
  covering shared-model consumption, validated descriptions, bash and
  tool-specific previews, scope/rule presentation, syntax-derived risk hints,
  oversized-input caps and folds, effective-command display, and its
  display-only boundary.

### Modified Capabilities

## Impact

- `maki-ui`: `components/permission_prompt.rs` body building moves into a core
  body module; `metrics()` consumes cached blocks and never rebuilds or
  highlights. Reuses `components/code_view.rs`, `highlight.rs`,
  `tool_display.rs` style resolution, and theme generation.
- `maki-agent`: consumes the shared model from `permission-prompt-context`;
  description normalization becomes the single source used by bash and tool
  headers; scope generalization and broad-rule classification helpers. No
  permission decision or rule-recording changes.
- `maki-highlight`: synchronous cached highlighting with theme-generation
  invalidation; precomputed spans are used when the model supplies them.
- Tool plugins: bash `description_of`/`parse_cd_hint` and edit/write/read
  header summaries align with the shared description rules. Lua helper APIs
  stay with `permission-prompt-plugin-kit`.
- Docs: permissions prompt behavior and any hooks reference wording that
  describes the body; generated Lua API output unchanged apart from references.
- No changes to ACP/SDK/headless permission prompts, session file formats, or
  the existing `permission.prompt` decision slot.
