# Spec Delta

## Purpose

Defines the shared normalized permission prompt model and the context, redaction, temporary buffer, highlighting, invalidation, and diagnostics contracts consumed by host and Lua permission prompt views.

## ADDED Requirements

### Requirement: Shared normalized permission prompt model

A permission prompt SHALL be built once from the permission check, input, and scopes and projected to the agent event, the TUI prompt request, and the Lua view request. Existing `scopes`, `allow_scopes`, and `input` fields SHALL remain available and compatible.

#### Scenario: All projections agree

- **WHEN** a gated tool call requires a prompt
- **THEN** the permission event, UI request, and Lua view request expose the same request identity, tool, input, scopes, and allow scopes

#### Scenario: Existing fields stay compatible

- **WHEN** a consumer reads `scopes`, `allow_scopes`, or `input`
- **THEN** those fields keep their existing meaning and shape

#### Scenario: Event additions are additive

- **WHEN** a permission request event is serialized or read by an older decoder
- **THEN** new model fields are additive with defaults and do not break existing field decoding

### Requirement: Prompt model includes rules, display metadata, and queue context

The model SHALL include aligned scope-to-rule pairs, normalized content-gated tool and shell facts, optional display-only tool metadata (description, workdir, timeout, background, effective command), session, task, subagent, queue depth, project-answer and trust state, and preview and highlight data. Display metadata SHALL NOT affect authorization.

#### Scenario: Aligned scope and rule pairs

- **WHEN** a prompt has scopes and matching generalized rules
- **THEN** the model exposes each scope alongside its aligned rule, with absent rules represented explicitly

#### Scenario: Optional display metadata

- **WHEN** the tool supplies a description, workdir, timeout, background state, or effective command
- **THEN** the model includes those display fields, and fields the tool does not supply are omitted

#### Scenario: Display metadata never authorizes

- **WHEN** effective command or other display metadata differs from the executed input
- **THEN** permission checks, decisions, and recorded rules are unchanged

#### Scenario: Session, task, queue, and trust context is present

- **WHEN** a prompt belongs to a subagent, task, queue, or trusted or untrusted project
- **THEN** the model reports the relevant session, task, subagent, queue depth, project-answer, and trust state

### Requirement: Model carries normalized tool and shell facts

The shared model SHALL carry content-gated normalized tool fields (description, workdir, timeout, background, paths, ranges, diff blocks) and structured bash analysis (ordered steps, pipelines, redirects, heredocs, complexity, forced flag) produced once outside the UI. Core rendering and Lua projections SHALL consume these fields instead of reparsing shell input.

#### Scenario: Bash analysis is shared

- **WHEN** a bash prompt opens
- **THEN** the model exposes ordered steps, pipelines, redirects, heredocs, complexity, and the forced flag
- **THEN** the core body and Lua projection consume the same facts

#### Scenario: Tool fields are normalized

- **WHEN** a bash or file-tool prompt opens
- **THEN** the model carries the applicable normalized fields and omits non-applicable ones

#### Scenario: UI does not reparse commands

- **WHEN** the built-in body renders a bash command
- **THEN** it uses the model facts without parsing shell input

#### Scenario: Normalized facts are content-gated

- **WHEN** a layer lacks `session_read`
- **THEN** normalized tool and shell facts are withheld with the other content fields

### Requirement: Structured prompt cause is informational

The model SHALL expose a structured cause derived from the existing permission policy without changing any decision or check order: no matching allow rule, outside-cwd where determinable, rule held or escaped, plugin escalation, or forced/complex construct.

#### Scenario: No matching allow rule

- **WHEN** a scope has no matching allow rule and the default asks
- **THEN** the cause reports no matching allow rule

#### Scenario: Outside cwd where determinable

- **WHEN** a file-write scope lies outside the working directory
- **THEN** the cause reports outside-cwd when the policy can determine it

#### Scenario: Rule held or escaped

- **WHEN** plan mode or an approval gate withholds a standing approval
- **THEN** the cause reports the rule was held or escaped

#### Scenario: Plugin escalation

- **WHEN** a tool input hook escalated the call with an ask reason
- **THEN** the cause reports plugin escalation

#### Scenario: Forced or complex construct

- **WHEN** a tool forces a prompt for a complex or unterminated construct
- **THEN** the cause reports a forced or complex prompt

#### Scenario: Cause does not change decisions

- **WHEN** any cause is attached to a prompt
- **THEN** allow, deny, and prompt decisions and their order are identical to behavior without the cause

### Requirement: Lua view context includes theme generation and layout

The `ui.permission_prompt` view context SHALL carry width, available rows, expanded state, layout reason (`open`, `resize`, `expand`, `collapse`, `theme`), and the current theme generation. The host SHALL skip Lua and precomputation when no layer exists and SHALL NOT expose a Lua `has_layers` flag.

#### Scenario: View reads context

- **WHEN** a layer receives a permission prompt view
- **THEN** it can read width, available rows, expanded state, layout reason, and theme generation

#### Scenario: No layer skips Lua

- **WHEN** no plugin layers `ui.permission_prompt`
- **THEN** the host renders the built-in body without calling Lua or precomputing a view request

#### Scenario: No redundant layer flag

- **WHEN** a layer inspects the view context or request
- **THEN** no tautological `has_layers` flag is present

### Requirement: Per-layer session_read redaction

Each `ui.permission_prompt` layer SHALL receive a view built for its own grants and ceiling. Content fields, including `input`, `scopes`, `allow_scopes`, content-bearing reason text, previews, and highlighted or file-context data, SHALL be withheld without `session_read` while structural metadata remains. The host SHALL warn once per plugin.

#### Scenario: Layer with session_read sees content

- **WHEN** a plugin holding `session_read` layers `ui.permission_prompt`
- **THEN** it receives all content fields for the prompt

#### Scenario: Layer without session_read gets redacted content

- **WHEN** a plugin without `session_read` layers `ui.permission_prompt`
- **THEN** it receives structural metadata with every content field withheld or redacted
- **THEN** the host warns once for that plugin

#### Scenario: Ceiling-limited layer is redacted

- **WHEN** a layer was set under a ceiling that lacks `session_read`
- **THEN** its view withholds content fields even if the plugin's own grants include them

#### Scenario: Content-bearing reason is gated

- **WHEN** a prompt reason carries content and the layer lacks `session_read`
- **THEN** the content-bearing reason text is withheld while non-content request metadata remains

### Requirement: Default body and prev respect the caller's grants

Each layer's default `prev` SHALL be built for that layer's grants and ceiling, so content from a privileged inner layer SHALL not leak to an unprivileged outer layer through `prev` or a returned body's metadata.

#### Scenario: Unprivileged outer wraps privileged inner

- **WHEN** an unprivileged outer layer calls `prev` around a privileged inner layer
- **THEN** the returned default body contains no content from the inner layer that the outer layer may not read

#### Scenario: Privileged outer sees its permitted view

- **WHEN** a privileged outer layer calls `prev` around an unprivileged inner layer
- **THEN** the outer layer's own request view carries content its grants allow and a body returned through `prev` remains limited by the grants of the layers that produced it

#### Scenario: Privileged chain receives highlighted default

- **WHEN** every layer from the caller outward may read content and calls `prev`
- **THEN** the default body includes the content and highlight data permitted for that chain

#### Scenario: Redaction covers previews and highlight data

- **WHEN** a layer lacks `session_read` and the default or a lower layer would supply previews or highlighted content
- **THEN** the layer receives no highlighted or preview content

### Requirement: Temporary Buf contract for synchronous views

A `ui.permission_prompt` layer SHALL be able to create and return a temporary `Buf` within the request task scope. The host SHALL convert the returned value to an immutable snapshot. Click/change callbacks and host commands SHALL not transfer, buffers SHALL be cleaned at scope end, and a non-scratch `Buf` SHALL not claim the live tool slot.

#### Scenario: Layer creates and returns a Buf

- **WHEN** a synchronous layer creates a `Buf` and returns it or `{ body = Buf }`
- **THEN** the host accepts the body and renders it in the prompt viewport

#### Scenario: Returned body is an immutable snapshot

- **WHEN** a layer mutates its `Buf` after returning it
- **THEN** the displayed prompt body does not change

#### Scenario: Callbacks and host commands do not transfer

- **WHEN** a layer registers click or change handlers or attempts a host command from the view
- **THEN** those handlers or commands have no effect on the host or the displayed body

#### Scenario: Temporary buffers are cleaned up

- **WHEN** the view request scope ends
- **THEN** temporary buffers created for the view are released

#### Scenario: Non-scratch does not claim the live slot

- **WHEN** a layer creates a `Buf` without `scratch` in the permission prompt view
- **THEN** it does not replace or claim the live tool output slot

### Requirement: Host pre-highlights the default body

The host SHALL pre-highlight or precompute the built-in default body using the highlight cache and theme generation, and the default `prev` SHALL return that highlighted snapshot. Theme changes SHALL re-request the view. Synchronous Lua callbacks SHALL not need async highlighting, and large bodies MAY fall back to plain text.

#### Scenario: Default body is highlighted

- **WHEN** a layer calls `prev` or no layer replaces the body
- **THEN** the default body uses host-highlighted spans for the current theme

#### Scenario: Theme change refreshes highlighting

- **WHEN** the theme changes while a permission prompt view is open
- **THEN** the host re-requests the view with the theme layout reason and refreshed highlight data

#### Scenario: Synchronous view needs no async highlight

- **WHEN** a synchronous view callback runs
- **THEN** its arguments already carry host-prepared highlight data and it does not need async `maki.ui.highlight`

#### Scenario: Large body falls back to plain

- **WHEN** the default body exceeds the host's pre-highlight budget
- **THEN** the host supplies a plain snapshot without highlighting

### Requirement: View updates are non-blocking and invalidated

While a view is in flight the host SHALL render the built-in or last valid body for the same request. The host SHALL skip Lua without layers, coalesce requests per frame, run no Lua on repaint or scroll, drop stale replies, and include queue depth, project answer/trust, layer or permission revision, width, rows, expanded state, and theme in the invalidation signature.

#### Scenario: In-flight view keeps the prompt populated

- **WHEN** a layer has not answered the current view request
- **THEN** the prompt renders the built-in body or the last valid body for that same request

#### Scenario: Repaint and scroll do not call Lua

- **WHEN** the prompt repaints or the user scrolls the body
- **THEN** the host does not invoke the Lua view chain

#### Scenario: Requests are coalesced per frame

- **WHEN** layout, queue, trust, or theme changes more than once in a frame
- **THEN** the host sends at most one view request for that frame's final state

#### Scenario: Stale replies are dropped

- **WHEN** a reply arrives after the request changed, the queue advanced, permissions changed, or the layout or theme generation changed
- **THEN** the host discards the stale reply and does not paint it

#### Scenario: Signature covers queue and trust changes

- **WHEN** queue depth, project-answer state, trust, or layer or permission revision changes
- **THEN** the host treats the current view as invalidated and re-requests it

### Requirement: Prompt chrome, expansion, and queue transitions stay stable

The shared view context SHALL preserve host-owned chrome, expansion, and queue transitions, and SHALL NOT move interaction authority to layers.

#### Scenario: Chrome stays pinned while scrolling

- **WHEN** the prompt body overflows and the user scrolls the body
- **THEN** the header, notices, queue indicator, answer hints, and active deny editor remain visible

#### Scenario: Expand and collapse keep the request unanswered

- **WHEN** the user toggles expansion on a permission prompt
- **THEN** the body updates without answering or cancelling the request

#### Scenario: Queue advance resets view state

- **WHEN** the front request is answered and the next request becomes visible
- **THEN** scroll, expansion, and the previous request's body are reset for the new request

### Requirement: View failures are attributed and fall back

A layer that throws, returns an invalid value (including a non-`Buf` or unexpected function), exceeds the shared deadline, or yields SHALL cause the built-in body to be used for that view. The host SHALL log a per-layer failure with slot, plugin, error, and relevant fields and SHALL name the active layer when a shared chain wait is abandoned.

#### Scenario: Layer throws or returns invalid value

- **WHEN** a layer throws, returns a non-`Buf` value, or returns an unexpected function
- **THEN** the host logs the failure attributed to that layer and renders the built-in body

#### Scenario: Layer yields or misses the deadline

- **WHEN** a layer yields or the shared chain deadline expires
- **THEN** the host logs the failure attributed to the active layer when known and renders the built-in body

#### Scenario: Repeated failures are logged per generation

- **WHEN** the same layer fails across repeated view generations
- **THEN** each failed generation is logged with attribution and the layer is not silently disabled unless existing slot conventions require it

#### Scenario: Prompt stays answerable after failure

- **WHEN** any view failure occurs
- **THEN** the prompt remains open, answerable, and host-owned
