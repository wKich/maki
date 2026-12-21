# Design

## Context

See `proposal.md` - Why.

The shipped prompt (`maki-ui/src/components/permission_prompt.rs`) renders a
flat `Vec<SnapshotLine>` built by `builtin_body`, which lists only `scopes` and
`allow_scopes`. `metrics()` converts that snapshot to wrapped rows and `view()`
renders it inside the host-owned chrome, viewport, scroll, and expand states
from `permission-prompt-views`. The `ui.permission_prompt` slot receives the
same `builtin_body` snapshot as its default.

The sibling changes define the inputs this change consumes:

- `permission-prompt-context`: shared normalized prompt model in `maki-agent`
  with structured cause and context, per-layer redaction, pre-highlighted or
  precomputed body spans, invalidation, and diagnostics.
- `permission-prompt-effective-command`: optional display-only effective
  command, never an authorization input.
- `permission-prompt-plugin-kit`: Lua helpers and real precomputed file
  context. Core previews do not read files.

The existing bash plugin already has `parse_cd_hint` and `description_of`, and
`maki-agent/src/permissions.rs` owns `generalized_scopes`,
`is_universal_scope`, and `scope_matches`. `maki-highlight` offers synchronous
theme-aware cached highlighting through theme generations. `maki-agent/src/diff.rs`
(`compute_hunks`) and `maki-ui/src/components/code_view.rs` already render
diff and syntax spans without touching the filesystem.

## Goals / Non-Goals

**Goals:**

- Make the built-in body useful for long bash commands, edits, writes, reads,
  webfetch, and MCP calls without any plugin loaded.
- Keep the body a pure view over the shared model: no shell parsing, file I/O,
  or permission logic in `maki-ui`.
- Produce deterministic, testable blocks so the host viewport and the Lua
  default body share one representation.
- Bound every payload before highlighting or wrapping.

**Non-Goals:**

- Replacing the host chrome, viewport, scroll, expand, or `ui.permission_prompt`
  slot mechanics from `permission-prompt-views`.
- Adding Lua helper APIs or reading real file context for previews; that is
  `permission-prompt-plugin-kit`.
- Producing or deciding effective-command rewrites; that is
  `permission-prompt-effective-command`.
- Changing permission decisions, generalization rules, rule recording, session
  formats, or non-TUI frontends.
- Running a shell parser inside `maki-ui`.

## Decisions

### 1. Consume a normalized model instead of parsing in the UI

`maki-ui` receives a normalized prompt model from `permission-prompt-context`.
The model carries the already-parsed command structure the body needs:

- authorized command text, optional display-only effective command, and the
  leading-`cd` split with workdir;
- logical operator boundaries (`&&`, `||`, `;`, `|`), quote and heredoc
  ranges, and multiline offsets;
- normalized syntax facts for hints: command words, redirects, substitutions,
  subshells, and loops;
- normalized description and fallback summary, tool input, scopes, generalized
  rules, cause, structured context, and pre-highlighted or precomputed body
  spans;
- redaction state and a model revision for invalidation.

The core body formats and lays out those facts into blocks and spans. When a
model revision lacks a structured fact, the body degrades to plain text instead
of reparsing. This keeps the no-shell-parsing rule in `maki-ui` and lets the
host and Lua layers agree on parsing, redaction, and invalidation.

Alternatives:

- **Parse commands in `maki-ui`:** duplicates tree-sitter and bash plugin
  grammar in the UI thread, risks disagreeing with the scopes actually checked,
  and violates the layer boundary.
- **Call the Lua parser from the body:** adds cross-thread latency and failure
  modes to rendering a permission prompt.
- **Ask plugins to supply every preview:** makes core depend on plugins and
  leaves the default body weak.

### 2. Block-structured body with host-owned viewport

The body is a list of semantic blocks rather than pre-wrapped text lines:
command, workdir/metadata, description, diff or tool preview, scope/rule
mapping, effect hints, and folded summaries. Each block yields styled spans;
the host renderer wraps those spans into the existing body viewport and keeps
scroll, expand, chrome, and answer hints unchanged. `builtin_body` for
`ui.permission_prompt` becomes the snapshot of these blocks, so Lua layers still
wrap or replace the built-in body without gaining viewport control.

Blocks separate payload from governance:

- **Payload blocks** (command, heredoc, content, JSON, previews) are capped and
  foldable.
- **Governance blocks** (scopes, generalized rules, broad flags, warnings,
  escalation cause, risk hints) are always materialized and never replaced by
  a fold summary or payload cap.

Alternatives:

- **Keep a flat line list:** makes folds, caps, ordering, and per-block testing
  brittle.
- **Let the model return final wrapped rows:** couples the model to terminal
  width and defeats host wrapping and cached measurement.
- **Let folding hide the whole body:** risks hiding the exact scopes and rules
  the user is approving.

### 3. One description normalizer shared with headers

Description validation lives with the shared model in `maki-agent`, not in the
body renderer or per plugin. A description is usable only when it is non-empty
after trimming, differs from the command and the safe leading-`cd` tail, and is
within the length cap (truncated with a marker when over). The model carries
the usable description plus a fallback summary derived from normalized input.
The core body renders that result; the bash plugin's `description_of` and
tool/header summaries use the same normalizer or consume the same model fields,
so a header and the prompt cannot disagree.

Fallbacks are built from normalized input for tools without a description:
edit/multiedit/edit_lines/write use the path and operation, read uses path and
range, webfetch uses URL and format, and MCP uses the qualified tool name.

Alternatives:

- **Keep `description_of` in `plugins/bash/init.lua` only:** leaves
  `maki-ui` and Lua headers free to drift on trimming, command equality, `cd`
  tails, and the length cap.
- **Validate separately in the body:** two sources of truth, guaranteed to
  diverge on edge cases.

### 4. Bash formatting is structural and quote-safe

The bash block renders the authorized command with syntax highlighting from
precomputed spans or `maki-highlight`'s synchronous cache. Wrapping considers
the model's logical operator and quote/heredoc ranges: it prefers a break after
an operator with a hanging indent, never breaks inside quotes or heredocs, and
preserves heredoc bodies verbatim. Multiline scripts get line numbers; the
block shows total line and byte counts.

Leading `cd <dir> &&` from the model becomes a separate workdir row and the
remaining command is shown as the command. Explicit workdir, timeout, and
background inputs render as separate metadata rows.

The body builds spans once per model revision and width, and layout
measurement reuses cached blocks. `metrics()` never invokes the highlighter.
Theme changes invalidate through the model's theme reason and the highlight
theme generation; named styles resolve when painting.

Alternatives:

- **Wrap by display width alone:** splits commands mid-token and inside quoted
  arguments, and breaks heredocs.
- **Highlight during `metrics()`:** repeats expensive syntax work on every
  layout pass and can jank resize/scroll.
- **Rewrite the command to show workdir:** loses the fact that the user
  authorized the `cd` prefix; a separate row keeps the mapping exact.

### 5. Scope and rule presentation is deduplicated and honest

The governance block shows requested scopes in input order with duplicates
collapsed, and generalized allow rules with duplicates collapsed. A rule that
is identical to its scope or does not widen it is hidden; a scope whose rule
differs shows the rule next to it. Broad rules get an explicit flag derived by
a helper beside `generalize_scope`/`is_universal_scope` in `maki-agent`:
universal `*`, directory subtrees such as `src/**`, MCP tool wildcards, and
command wildcards such as `npm *` that cover many subcommands. Broad flags are
advisory labels, not blocking decisions.

Alternatives:

- **Show raw `scopes` and `allow_scopes`:** repeats identical rules, hides the
  mapping, and gives no hint that `src/**` or `npm *` is much wider than the
  call being approved.
- **Hide broad rules:** removes information the user needs to answer "always".
- **Compute scope generalization in the body:** duplicates permission manager
  logic and can disagree with what will be saved.

### 6. Tool previews are pure input derivations

Each preview is built from normalized input, never the filesystem:

- **edit / multiedit:** path, per-edit old/new snippet diffs using existing
  diff helpers and `-`/`+` markers, labeled as snippets.
- **edit_lines:** path, start-end range, old `expect` and new text diff.
- **write:** path, append versus replace intent, and content snippet; new-file
  or overwrite labels appear only when model context makes them derivable.
- **MCP:** pretty key/value argument lines with bounded nested JSON values.
- **webfetch:** URL, method, and format.
- **read:** path and requested line range.
- **unknown tools/inputs:** bounded pretty-printed JSON fallback.

Snippet diffs do not invent line numbers or file context; only line ranges
present in the input are shown. Real file context remains the plugin kit's
responsibility.

Alternatives:

- **Read the file to produce real context:** makes prompt render do I/O, fails
  on unreadable or huge files, and races with edits.
- **Show raw JSON for every tool:** readable enough for MCP, poor for edits and
  long content.
- **Let each tool plugin format its own preview in core:** core cannot rely on
  a plugin being enabled or trusted.

### 7. Effect and risk hints come from syntax facts, not prose

Hints are conservative, advisory labels derived from the model's syntax facts:
destructive verbs, redirects or writes, network tools, privilege elevation such
as `sudo`, subshell or command substitution, and loops. Wording describes the
observed construct without claiming safety or danger. Model-written
descriptions are never scanned for risk. Hints are display-only and cannot
filter, block, or auto-answer a request.

Alternatives:

- **Ask the model to describe risk:** untrusted prose, non-deterministic, and
  can be wrong in the dangerous direction.
- **Block or warn on hints:** moves policy into presentation and changes
  decisions outside the permission manager.
- **No hints:** leaves the user to spot `sudo`, redirects, or loops in a long
  highlighted command.

### 8. Caps before formatting, folds only for payloads

Command, heredoc, and content payloads pass through byte and line caps before
highlighting, diffing, or wrapping. Capping records a truncated flag and the
full total line and byte counts, which the block shows. Long payloads collapse
to a folded summary such as `341 lines · expands`; the expanded state renders
up to a larger but still bounded expanded limit. Governance blocks are never
capped or folded.

Alternatives:

- **Render first and truncate the frame:** pays highlight and layout cost for
  content the user will never see.
- **One global body cap:** loses totals and makes folds indistinguishable from
  missing content.
- **Fold scopes and warnings too:** hides the information the prompt exists to
  show.

### 9. Effective command is a separate display-only field

When the model carries a display-only effective command from
`permission-prompt-effective-command`, the command block shows it with a
visible display-only label and keeps the authorized input as the fallback.
Scopes, generalized rules, risk hints, and authorization continue to derive
from the authorized input. The body never rewrites the scope set or saved rule
from the effective command.

Alternatives:

- **Replace the command field in the model:** makes it impossible to tell what
  was authorized and risks saving rules from the display rewrite.
- **Show only the effective command:** hides the input the permission check
  evaluated.

### 10. Caching and theme invalidation follow the model lifecycle

The body cache is keyed by model revision, body width, expanded state, and
theme generation. Precomputed spans from the model win; otherwise highlight
spans come from `maki-highlight`'s cache keyed by content hash and theme
generation. `metrics()` and `view()` read the cache; only a revision, width,
expand, or theme change rebuilds. The host's existing view request lifecycle
(open, resize, expand/collapse, theme) drives invalidation, and custom Lua
bodies from `permission-prompt-views` are unaffected.

Alternatives:

- **Rebuild on each frame:** wastes work on scroll and cursor movement.
- **Separate highlight worker for the prompt:** adds async ordering and stale
  reply handling for content small enough to highlight synchronously behind
  caps.

## Implementation Shape

- **`maki-agent` (shared model surface):** consume the prompt model types from
  `permission-prompt-context`; add or extend pure helpers for normalized
  description/fallback, broad-rule classification beside
  `generalized_scopes`/`is_universal_scope`, and the structured command facts
  the body needs (or consume them from the context model). No decision changes.
- **`maki-ui` new core body module** (e.g.
  `maki-ui/src/components/permission_body.rs`): block types, caps, folding,
  bash formatter/wrapper, scope/rule presenter, risk hints, and tool previews.
  Pure over the model, `maki_highlight`, `maki_agent::diff`, and theme.

- **`maki-ui/src/components/permission_prompt.rs`:** replace `builtin_body`
  with the core body renderer, cache rendered blocks per request revision,
  width, expanded state, and theme generation, and make `metrics()` consume
  cached lines without rebuilding. Keep `view_request`, `builtin_body`
  snapshots for `ui.permission_prompt`, chrome, and scroll/expand untouched.
- **`plugins/bash/init.lua`:** route `description_of` and the header's
  workdir/description handling through the shared normalization path so header
  and prompt agree; keep `parse_cd_hint` behavior identical.
- **Tests:** unit tests in the core body module for description normalization,
  bash formatting/wrapping/heredoc/risk cases, scope dedupe/broad flags, every
  tool preview, caps/folds, theme/cache invalidation, and narrow widths; the
  existing `permission_prompt.rs` tests pin chrome, expand, scroll, queue, and
  answer-key contracts against the new body.
- **Docs:** update the permission prompt section in
  `site/docs/content/permissions/_index.md` and any matching hooks/lua-api
  reference wording. Generated Lua API output stays unchanged except references
  if needed, checked with `just gen-docs-check`.

## Risks / Trade-offs

- **Model/body contract drift** → keep shell facts in the model from
  `permission-prompt-context`; the body only formats and degrades to plain text
  when a fact is absent.
- **False or noisy risk hints** → small conservative syntax table, advisory
  wording, tests for benign commands and for prose that mentions danger, and no
  effect on decisions.
- **Broad-rule misclassification** → deterministic classifier shared with rule
  generalization, tests for `npm *`, MCP `*`, `src/**`, and exact scopes;
  broaden or narrow the list without changing speaking behavior.
- **Snippet previews misread as real file context** → label snippets, only show
  line numbers present in input, and defer real context to plugin-kit.
- **Large inputs causing render stalls** → cap before highlight/diff/wrap,
  compute totals without retaining full duplicate strings, cache layout in
  `metrics()`, and test huge command/heredoc/content inputs.
- **Folding hides decision-relevant data** → only payload blocks fold; scopes,
  rules, warnings, cause, and hints stay materialized.
- **Effective command mistaken for authorization** → separate field, visible
  display-only label, authorized-input fallback, and tests that decisions and
  saved rules still use authorized input.
- **Stale highlight spans after theme change** → key caches by highlight theme
  generation and re-render on the model's theme invalidation reason.
- **Narrow terminals** → hanging indents and metadata rows degrade by wrapping,
  never panic or emit unbounded rows; test widths around the minimum chat/prompt
  layout.

## Open Questions

None for v1. The broad-rule wording list and cap constants are implementation
constants with tests and can be tuned without changing the capability contract.
