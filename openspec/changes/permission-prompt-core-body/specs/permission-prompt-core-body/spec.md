# Spec Delta

## Purpose

Defines the built-in permission prompt body shown in the TUI: how it presents shell commands, tool previews, permission scopes, risk hints, and oversized input from the shared prompt model while remaining display-only.

## ADDED Requirements

### Requirement: Core built-in body renders from the shared prompt model
The built-in permission prompt body SHALL consume the shared normalized prompt model, including structured cause and context, per-layer redaction, and precomputed body content. The host SHALL retain chrome, viewport, wrapping, scrolling, and expansion. Body construction SHALL NOT parse shell input in the UI layer.

#### Scenario: Structured context renders as blocks
- **WHEN** a permission request carries normalized cause, context, and body blocks
- **THEN** the built-in body renders those blocks in a readable order without reinterpreting the request

#### Scenario: Redacted content stays hidden
- **WHEN** the shared model withholds content fields after per-layer redaction
- **THEN** the built-in body omits that content and shows only the remaining structural context

#### Scenario: Host viewport contract is preserved
- **WHEN** the built-in body is longer than the available prompt area
- **THEN** the host still owns the header, answer hints, viewport, wrapping, scrolling, and expand state

### Requirement: Body measurement and highlighting are cached and theme-aware
Body layout measurement SHALL use precomputed or cached blocks and SHALL NOT rebuild or highlight content during measurement. The body SHALL prefer pre-highlighted spans supplied by the shared model and otherwise use synchronous cached highlighting that invalidates on theme change.

#### Scenario: Measuring height does not rebuild content
- **WHEN** the prompt measures its height or repaints without a model, width, or theme change
- **THEN** cached body blocks and spans are reused and no parsing or highlighting runs

#### Scenario: Theme change refreshes styling
- **WHEN** the active theme changes
- **THEN** named styles and highlighted spans refresh through the model or theme invalidation path

#### Scenario: Precomputed spans are preferred
- **WHEN** the shared model supplies highlighted or precomputed body spans
- **THEN** the body uses them without re-highlighting the source text

### Requirement: Command descriptions are validated once
Command descriptions SHALL be normalized by one shared rule used by both tool headers and the prompt body: present, trimmed, not equal to the command or the safe leading-`cd` tail, and length-capped. Tools without a supplied description SHALL receive a fallback description derived from their input.

#### Scenario: Blank or restated descriptions are rejected
- **WHEN** a description is blank, whitespace-only, equal to the command, or equal to a safe leading-`cd` tail
- **THEN** the description is treated as absent rather than shown

#### Scenario: Overlong descriptions are capped
- **WHEN** a description exceeds the length cap
- **THEN** it is truncated to the cap with a visible marker

#### Scenario: Fallbacks cover tools without a description
- **WHEN** a request has no usable description for edit, multiedit, edit_lines, write, read, MCP, or webfetch
- **THEN** the prompt shows a fallback derived from the tool input

#### Scenario: Heads and prompts agree
- **WHEN** the same request is shown in the tool header and the permission prompt body
- **THEN** both use the same validated description text

### Requirement: Bash commands show structure and highlighting
The body SHALL syntax-highlight bash commands, wrap them at logical operators (`&&`, `||`, `;`, `|`) with a hanging indent, and preserve quotes and heredocs. Multiline scripts SHALL carry line numbers, and the body SHALL show line and byte counts.

#### Scenario: Wrapping respects logical operators
- **WHEN** a highlighted command exceeds the available width at a logical operator
- **THEN** the body wraps there with a hanging indent instead of splitting mid-token

#### Scenario: Quotes and heredocs stay intact
- **WHEN** a command contains quoted strings or a heredoc
- **THEN** the body preserves their contents and does not wrap inside them

#### Scenario: Multiline script shows numbering and counts
- **WHEN** a bash command spans multiple lines
- **THEN** each script line has its number and the body shows total line and byte counts

### Requirement: Bash leading cd and options are explicit metadata
A safe leading `cd ... &&` prefix SHALL be shown as a separate workdir row instead of as part of the command. Explicit workdir, timeout, and background settings SHALL be shown as separate metadata.

#### Scenario: Leading cd moves to the workdir row
- **WHEN** a bash command starts with a safe `cd <dir> && <rest>`
- **THEN** the body shows `<dir>` as workdir and renders `<rest>` as the command

#### Scenario: Explicit metadata is shown
- **WHEN** a bash input sets workdir, timeout, or background
- **THEN** the body displays each setting with its role rather than only inside raw JSON

### Requirement: Scopes and generalized rules are deduplicated and classified
The body SHALL show each requested command once and each generalized allow rule once, hide rules that do not widen the requested scope, flag broad rules such as `npm *`, `MCP *`, and `src/**`, and show which rule each scope generalizes to.

#### Scenario: Duplicate scopes and rules collapse
- **WHEN** a request repeats a command or two scopes generalize to the same rule
- **THEN** the body displays each command and each generalized rule only once

#### Scenario: No-widening rules are hidden
- **WHEN** a generalized rule is identical to its requested scope and grants nothing wider
- **THEN** the body hides that rule and shows only the requested scope

#### Scenario: Broad rules are flagged
- **WHEN** a generalized rule is broad, such as `npm *`, an MCP wildcard, or `src/**`
- **THEN** the body visibly flags it as broad

#### Scenario: Scope to rule mapping is visible
- **WHEN** a requested scope generalizes to a different allow rule
- **THEN** the body shows the scope and the rule it maps to

### Requirement: File edit previews are built without file I/O
The body SHALL render previews for edit, multiedit, edit_lines, and write from normalized input only, showing the path, line ranges where known, and snippet diffs with `-` and `+` markers. Overwrite, new-file, or append intent SHALL appear when derivable. Previews SHALL NOT read files or fabricate line numbers or file context.

#### Scenario: Edit shows path and diff markers
- **WHEN** an edit or multiedit request has old and new text
- **THEN** the body shows the path and old/new snippet diff lines marked with `-` and `+`

#### Scenario: edit_lines shows the replaced range
- **WHEN** an edit_lines request names a start and end line
- **THEN** the body shows the path and that line range with the replacement snippet

#### Scenario: Write intent is derived honestly
- **WHEN** a write request is a full overwrite, new file, or append
- **THEN** the body labels that intent only when the input supports it and labels snippets as input snippets rather than file context

#### Scenario: No file access during preview
- **WHEN** the body builds an edit or write preview
- **THEN** it performs no filesystem reads or writes

### Requirement: MCP, web, read, and unknown tools have previews
The body SHALL render tool-specific previews from normalized input: MCP arguments as pretty key/value pairs, webfetch URL with method and format, read path with range, and a generic JSON preview for tools or inputs without a dedicated shape.

#### Scenario: MCP arguments are readable
- **WHEN** an MCP tool request carries JSON arguments
- **THEN** the body shows them as pretty key/value lines rather than one raw JSON string

#### Scenario: Webfetch preview names the request
- **WHEN** a webfetch request carries a URL, format, or method
- **THEN** the body shows the URL and the effective method and format

#### Scenario: Read preview shows path and range
- **WHEN** a read request carries a path and offset or limit
- **THEN** the body shows the path and requested line range

#### Scenario: Unknown tools fall back to JSON
- **WHEN** a request has no dedicated preview shape
- **THEN** the body shows a bounded pretty-printed JSON preview of the input

### Requirement: Effect and risk hints derive from syntax only
The body SHALL show conservative effect hints derived from command syntax, covering destructive verbs, redirects and file writes, network access, privilege elevation such as `sudo`, shell or command substitution, and loops. Hints SHALL use advisory wording, make no safety claims, and SHALL NOT be derived from model prose or affect permission decisions.

#### Scenario: Destructive or privileged commands are marked
- **WHEN** a command contains a destructive verb, `sudo`, or a network tool
- **THEN** the body shows an advisory effect hint naming the observed effect

#### Scenario: Redirects, substitutions, and loops are marked
- **WHEN** a command contains output redirection, command or subshell substitution, or a loop
- **THEN** the body shows the corresponding advisory hint

#### Scenario: Benign syntax gets no invented risk
- **WHEN** a command has none of the recognized syntax patterns
- **THEN** the body shows no effect hint even if the model description suggests danger

#### Scenario: Hints stay advisory
- **WHEN** an effect hint is shown
- **THEN** the prompt's answer options and decisions remain unchanged

### Requirement: Oversized payloads are capped and counted
The body SHALL cap oversized command, heredoc, and file-content payloads and mark them as truncated while reporting total line and byte counts. No input size SHALL produce an unbounded body or render.

#### Scenario: Huge command is capped
- **WHEN** a command exceeds the command cap
- **THEN** the body renders up to the cap, marks it truncated, and reports total lines and bytes

#### Scenario: Huge heredoc or content payload is capped
- **WHEN** a heredoc or file content exceeds its payload cap
- **THEN** the body renders up to the cap, marks it truncated, and reports total lines and bytes

#### Scenario: Rendering stays bounded
- **WHEN** a request contains very large input fields
- **THEN** the body and its layout measurement remain bounded by the configured caps

### Requirement: Long bodies fold without hiding governance
The body SHALL fold long previews into a compact summary that indicates expansion is available and SHALL apply separate expanded limits. Scopes, generalized rules, warnings, and escalation cause SHALL NOT be folded.

#### Scenario: Long preview shows a folded summary
- **WHEN** a body section exceeds the collapsed preview limit
- **THEN** it shows a summary such as `341 lines · expands` instead of the full section

#### Scenario: Expanded state shows more within limits
- **WHEN** the user expands the prompt
- **THEN** folded sections render up to their expanded limits and remain subject to payload caps

#### Scenario: Governance fields never fold
- **WHEN** a body contains scopes, rules, warnings, or an escalation cause
- **THEN** those fields stay materialized as body blocks and are not replaced by a fold summary or payload cap in collapsed or expanded state

### Requirement: Effective command is display-only
When a display-only effective command is supplied for a request, the body SHALL show it in place of the raw command while retaining a visible distinction from the authorized input and falling back to the authorized input when absent. Authorization, scopes, and recorded rules SHALL continue to use the authorized input.

#### Scenario: Effective command is shown
- **WHEN** a request carries a display-only effective command
- **THEN** the body shows the effective command and marks it as display-only

#### Scenario: Fallback to authorized input
- **WHEN** no effective command is supplied
- **THEN** the body shows the authorized input command

#### Scenario: Authorization is unaffected
- **WHEN** an effective command rewrites the displayed command
- **THEN** permission checks, scopes, and saved rules are computed from the authorized input

### Requirement: Core body is presentational only
The core body SHALL build display blocks and spans for the TUI from the shared model. It SHALL NOT perform file I/O, mutate session or permission state, or change permission decisions, rule recording, session files, or ACP, SDK, and headless prompts.

#### Scenario: Decisions are unchanged
- **WHEN** the core body renders any request
- **THEN** the resulting permission decision and recorded rules match behavior without the body changes

#### Scenario: Non-TUI frontends are unchanged
- **WHEN** a permission request is handled through ACP, SDK, or a headless run
- **THEN** the core body is not rendered and the prompt contract is unchanged

#### Scenario: Body construction is pure
- **WHEN** the core body builds a preview or formatted command
- **THEN** it uses only the shared model and input data and performs no filesystem or network access
