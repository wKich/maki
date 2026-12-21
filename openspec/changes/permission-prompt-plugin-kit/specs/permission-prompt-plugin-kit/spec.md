# Spec Delta

## Purpose

Gives Lua views on `ui.permission_prompt` host-normalized, permission-gated request data, precomputed file previews, pre-highlighted content, a synchronous diff helper, and clear temporary buffer and failure rules, so sync callbacks render rich prompts without reparsing shell, awaiting filesystem reads, or weakening host authorization.

## ADDED Requirements

### Requirement: Request additively projects the normalized model
`req` SHALL additively expose `scope_rules` in the same length and order as `scopes`, each `{ scope = string, rule = string }` naming the generalized rule the prompt would record. Existing `tool`, `tool_id`, `input`, `scopes`, `allow_scopes`, `reason`, `subagent_id`, `task_id`, `session_id`, `queued`, `project_answers`, `project_trusted`, and `redacted` fields SHALL keep their names and meaning.

#### Scenario: Scope rules align with scopes
- **WHEN** a bash prompt has scopes `cargo test` and `cargo build` with allow scope `cargo *`
- **THEN** `req.scope_rules` has two entries in the same order with scope `cargo test` and scope `cargo build`, each naming rule `cargo *`
- **THEN** `req.scopes`, `req.allow_scopes`, `req.input`, and existing metadata keep their values

#### Scenario: Existing request and context fields remain readable
- **WHEN** a layer reads a `ui.permission_prompt` request
- **THEN** `req.tool`, `req.tool_id`, `req.input`, `req.scopes`, `req.allow_scopes`, `req.reason`, identity, queue, and project fields still exist
- **THEN** `ctx` still carries `width`, `available_rows`, `expanded`, and `reason`

### Requirement: Bash requests expose structured shell analysis
For bash prompts, `req.bash` SHALL be projected from the shared normalized model with ordered `steps`, `pipelines`, `redirects`, `heredocs`, plus `complexity` (`"simple"` or `"complex"`) and `force` (boolean). Values SHALL reflect command text and order; non-bash prompts SHALL have no `req.bash`.

#### Scenario: Complex command is decomposed
- **WHEN** a bash prompt's command contains a pipeline, redirect, heredoc, and substitution
- **THEN** `req.bash.steps`, `pipelines`, `redirects`, and `heredocs` describe them in command order
- **THEN** `req.bash.complexity` is `"complex"` and `req.bash.force` reflects whether the prompt was forced

#### Scenario: Simple command stays simple
- **WHEN** a bash prompt's command is `cargo test`
- **THEN** `req.bash.steps` contains that command, `redirects` and `heredocs` are empty, and `complexity` is `"simple"`

#### Scenario: Non-bash prompt has no bash analysis
- **WHEN** a layer receives an edit prompt
- **THEN** `req.bash` is nil

### Requirement: Tool-specific fields and display metadata are normalized
`req` SHALL carry normalized tool fields: `description`, `workdir`, `timeout`, and `background` for bash; `paths`, `ranges`, and `diff_blocks` for file tools; and an additive `display` table (`effective_command = { text, spans, display_only = true }`, optional `workdir`, `description`, `rewritten`, `metadata`) when supplied. These fields SHALL be nil when not applicable, SHALL NOT replace `input` or scopes, and SHALL NOT affect authorization.

#### Scenario: Edit prompt exposes file fields
- **WHEN** a layer receives an edit prompt for a path and line range
- **THEN** `req.paths`, `req.ranges`, and `req.diff_blocks` describe the call
- **THEN** `req.display.effective_command`, when present, carries display text and spans marked `display_only = true`
- **THEN** `req.display` also exposes any supplied `workdir`, `description`, `rewritten`, and `metadata` fields

#### Scenario: Bash prompt exposes invocation fields
- **WHEN** a bash prompt has a description, workdir, timeout, and background flag
- **THEN** `req.description`, `req.workdir`, `req.timeout`, and `req.background` expose the normalized values

#### Scenario: Effective command is display-only
- **WHEN** the shared model supplies an effective command different from the raw input
- **THEN** `req.display.effective_command.text` shows the effective command
- **THEN** `req.input.command`, `req.scopes`, and `req.scope_rules` still describe the original call

### Requirement: Request content is gated by session_read
All content-bearing fields, including `input`, `scopes`, `allow_scopes`, `scope_rules`, `bash`, tool fields, `display`, `default_body`, `preview`, and content returned by `prev`, SHALL be available only to a layer holding `session_read`. Without it, content fields SHALL be nil, structural metadata SHALL remain, `redacted` SHALL be true, and the host SHALL warn once per plugin.

#### Scenario: Layer with session_read sees content
- **WHEN** a plugin holding `session_read` layers `ui.permission_prompt`
- **THEN** it receives `input`, scopes, `scope_rules`, bash and tool fields, `display`, `default_body`, and applicable `preview`

#### Scenario: Layer without session_read gets metadata only
- **WHEN** a plugin without `session_read` layers `ui.permission_prompt`
- **THEN** `req.redacted` is true and content fields are nil while structural metadata remains
- **THEN** the host warns once for that plugin

#### Scenario: Redacted layer cannot recover content through prev
- **WHEN** a layer without `session_read` calls `prev(req, ctx)`
- **THEN** the returned default body carries no gated content

### Requirement: Layout context includes theme generation
`ctx` SHALL keep `width`, `available_rows`, `expanded`, and `reason`, and SHALL add `theme_generation` as a monotonic integer generation that changes when the theme changes. `ctx` SHALL NOT include a `has_layers` flag; the host SHALL check layer presence itself to skip Lua and preview precomputation when no layer exists.

#### Scenario: Theme change advances the theme generation
- **WHEN** the theme changes and the host re-requests the view with reason `"theme"`
- **THEN** `ctx.theme_generation` differs from the previous view request's generation
- **THEN** `ctx.reason` is `"theme"`

#### Scenario: No layer skips Lua and precomputation
- **WHEN** no plugin layers `ui.permission_prompt`
- **THEN** the host renders the built-in body without invoking Lua or precomputing a file preview

#### Scenario: Context has no layering flag
- **WHEN** a view callback inspects `ctx`
- **THEN** `ctx` has layout fields and `theme_generation`, and no `has_layers` field

### Requirement: File previews are precomputed snapshots
For edit, write, and read prompts, when a layer exists and `session_read` is permitted, the host SHALL precompute a bounded, best-effort, read-only preview before Lua runs. `req.preview` SHALL carry `kind`, `path`, `snapshot = true`, `truncated`, `lines` (buf-compatible styled lines), and applicable hunk or context data; failures SHALL omit `preview` without failing the view.

#### Scenario: Edit prompt gets a diff preview
- **WHEN** a layer with `session_read` receives an edit prompt
- **THEN** `req.preview.kind` is `"edit"`, `req.preview.snapshot` is true, and `lines` and hunks describe the change
- **THEN** the preview is bounded by the host's line and byte limits

#### Scenario: Write and read prompts get file previews
- **WHEN** a layer with `session_read` receives a write or read prompt
- **THEN** `req.preview.kind` is `"write"` or `"read"`, with bounded context or hunk lines for the target path

#### Scenario: Preview failure is omitted
- **WHEN** the precomputed file read fails
- **THEN** `req.preview` is nil and the view callback still runs normally

#### Scenario: Oversized preview is truncated
- **WHEN** preview content exceeds the host's bounds
- **THEN** `req.preview.lines` contains only the bounded prefix and `req.preview.truncated` is true

#### Scenario: Redacted layer triggers no preview
- **WHEN** no layer holds `session_read`
- **THEN** the host precomputes no file preview and `req.preview` is nil

### Requirement: Previews are cached and never authorization
Previews SHALL be cached per prompt request across resize, expand, collapse, and theme re-requests, recomputed only when the request identity or input changes, and evicted under bounded capacity as prompts advance. They SHALL be point-in-time snapshots, display-only, never used to authorize or validate the call, and never read from inside the Lua callback.

#### Scenario: Layout changes reuse the snapshot
- **WHEN** the same prompt is re-requested for resize, expansion, or theme
- **THEN** the cached preview snapshot is reused without rereading the file

#### Scenario: A new prompt recomputes the preview
- **WHEN** the prompt advances to a different request identity or input
- **THEN** the preview is computed for the new request and old cache entries are bounded

#### Scenario: Stale snapshot never affects authorization
- **WHEN** the file changes after the preview is computed
- **THEN** the prompt still shows the labelled snapshot
- **THEN** scopes, rules, and the permission decision are unaffected

#### Scenario: Callback filesystem reads are not used
- **WHEN** a view callback attempts an asynchronous filesystem read
- **THEN** the callback yields and the host falls back to the built-in body instead of awaiting inside the view

### Requirement: View content is pre-highlighted and spans are structured
The host SHALL pre-highlight the built-in default body and expose it through `prev(req, ctx)` and as `req.default_body`, a sequence of buf-compatible styled lines. Pre-highlighted spans SHALL use named theme styles and theme-bound syntax colors refreshed on theme change, and SHALL appear in display metadata and preview lines; the host SHALL be the only syntax highlighter for view content.

#### Scenario: Default body carries highlighted spans
- **WHEN** a layer with `session_read` receives a prompt
- **THEN** `req.default_body` contains styled lines using named theme styles or theme-bound syntax colors
- **THEN** `prev(req, ctx)` returns the same pre-highlighted body

#### Scenario: Layer composes host-provided spans
- **WHEN** a layer builds a body from `req.default_body`, `req.display.effective_command.spans`, and `req.preview.lines`
- **THEN** the host renders the composed body without the plugin awaiting any highlight call
- **THEN** a theme change re-requests the body with theme-bound styles re-baked by the host

### Requirement: View callbacks cannot await highlighting
The synchronous view callback SHALL NOT await `maki.ui.highlight` or other async APIs; a call that yields SHALL fail that view and fall back to the built-in body. The plugin kit SHALL NOT add a generic synchronous syntax-highlight helper; host-precomputed spans cover normalized content, and custom text uses plain or named-style spans.

#### Scenario: Async highlight in a view falls back
- **WHEN** a view callback calls `maki.ui.highlight`
- **THEN** the call yields, the view fails over to the built-in body, and the prompt stays answerable

#### Scenario: Normalized content is already highlighted
- **WHEN** a layer renders normalized command, preview, or default body content
- **THEN** its pre-highlighted spans arrive synchronously in `req` and no highlight call is needed

### Requirement: Temporary view buffers are snapshotted and stripped
A view callback SHALL run in a temporary task scope bounded by the view deadline. Returned body lines SHALL be snapshotted before that scope ends, so mutations through retained handles do not change the prompt. Buffers with or without `scratch` SHALL be temporary in the view task, `buf:on` handlers and reply fields other than the body SHALL be stripped, and buffers SHALL be cleared with the task scope.

#### Scenario: Retained buffer mutation cannot change the prompt
- **WHEN** a layer returns a `Buf` and later mutates it through a retained handle
- **THEN** the prompt body keeps the lines that were snapshotted at return time

#### Scenario: Scratch and default buffers are both temporary
- **WHEN** a layer returns a `Buf` created with `scratch = true` and another created with the default options
- **THEN** both bodies render
- **THEN** the view task never publishes a live buffer and its buffers are cleared when the task scope ends

#### Scenario: Handlers and extra reply fields are stripped
- **WHEN** a layer registers `buf:on("click", ...)` or `buf:on("change", ...)`, or returns `{ body = buf, handlers = ... }` or other extra fields
- **THEN** the host takes only the body lines, attaches no handler, and ignores the extra fields
- **THEN** the registered handlers are cleared with the callback task scope

#### Scenario: Repeated views leave no buffers behind
- **WHEN** many view requests run for the same prompt
- **THEN** temporary buffers and handlers from earlier callbacks are gone

### Requirement: Defer and prev semantics are documented and testable
A layer SHALL defer by returning nothing or `nil`, or by returning `prev(req, ctx)`. `prev` SHALL return the default body or inner chain result as a `Buf` snapshot, run the rest of the chain exactly once, and throw in the layer on a second call or a call after the layer returns.

#### Scenario: Returning nothing defers to the inner chain
- **WHEN** an outer layer returns nothing or nil
- **THEN** the next inner layer or the default supplies the body

#### Scenario: prev continues the chain once
- **WHEN** a layer calls `prev(req, ctx)` once and modifies the returned body
- **THEN** the chain below it runs once and the modified body is rendered

#### Scenario: Reusing prev throws in the layer
- **WHEN** a layer calls `prev` twice or calls a stashed `prev` after returning
- **THEN** the call throws in the layer
- **THEN** the view falls back without re-running the chain

### Requirement: Invalid results and failures fall back safely
A layer that throws, returns an invalid body, attempts to await, or exceeds the view deadline SHALL make that view request render the built-in body. The host SHALL log the failure with plugin and slot context, SHALL NOT disable, unload, or mutate the layer, and SHALL retry normally on later view requests without blocking the prompt or its answer.

#### Scenario: Invalid return falls back and logs
- **WHEN** a layer returns a value that is not a `Buf` or `{ body = Buf }`
- **THEN** the prompt renders the built-in body and remains answerable
- **THEN** the failure is logged with plugin and slot context

#### Scenario: Throw, timeout, or yield falls back
- **WHEN** a layer throws, exceeds the view deadline, or yields while producing a body
- **THEN** the prompt renders the built-in body and remains answerable

#### Scenario: Repeated failures keep following the contract
- **WHEN** the same failing layer is asked for several view requests
- **THEN** each request falls back to the built-in body and logs its failure
- **THEN** the layer stays registered and answers are not blocked

### Requirement: Plugin kit is display-only and keeps host boundary
Normalized fields, previews, the diff helper, highlighted spans, and temporary buffers SHALL be display-only. They SHALL NOT change permission decisions, recorded rules, scopes, answer keys, confirmations, deny editing, queueing, viewport mechanics, session files, or non-TUI frontends, and the existing `permission.prompt` decision slot SHALL remain separate and unchanged.

#### Scenario: Rich view cannot change decisions or interaction
- **WHEN** a layer renders a preview or diff through the plugin kit
- **THEN** only the host answers the prompt, records rules, and runs confirmations and deny editing

#### Scenario: Non-TUI frontends are unchanged
- **WHEN** a permission prompt is handled through ACP, SDK, or a headless run
- **THEN** the plugin kit changes nothing in decisions or output
- **THEN** `permission.prompt` behavior is unaffected
