# Spec Delta

## Purpose

Lets the TUI show oversized permission requests without losing the answer hints, and lets Lua plugins customize only how a permission request's body is presented while the host keeps prompt decisions and interaction authoritative.

## ADDED Requirements

### Requirement: Oversized permission prompt bodies scroll

The permission prompt SHALL size its body to the space available in the terminal and SHALL let the user scroll the body when its content is taller than that space. The prompt SHALL indicate when more body content exists outside the visible viewport.

#### Scenario: Long command scrolls

- **WHEN** a permission request's body is taller than the available prompt body area
- **THEN** the prompt exposes a scrollable body and scrolling moves the visible body content through the whole request
- **THEN** the prompt shows an indicator that more body content is hidden

#### Scenario: Short body does not scroll

- **WHEN** a permission request's body fits in the available prompt body area
- **THEN** the prompt shows the whole body without a scroll offset or overflow indicator

### Requirement: Prompt chrome and answer hints stay visible

The permission prompt SHALL keep its header, project-trust notices, queue indicator, and answer hints fixed and visible while only the body scrolls. The deny guidance editor SHALL remain visible when active.

#### Scenario: Hints remain visible while scrolling

- **WHEN** a permission prompt's body overflows and the user scrolls to any position
- **THEN** the prompt's answer hints for its current state remain visible
- **THEN** the tool header and any queue or trust notices remain visible

#### Scenario: Deny editor stays pinned

- **WHEN** the user opens the deny guidance editor on an overflowing prompt
- **THEN** the deny editor and its hints remain visible regardless of the body scroll offset

### Requirement: Prompt bodies expand and collapse

The permission prompt SHALL support an expanded state for long bodies. The collapsed state SHALL show a compact summary or truncated body with an indication that details are available, and the user SHALL be able to toggle the expanded state without answering the request.

#### Scenario: User expands a long request

- **WHEN** the user activates the expand control on a collapsed long permission body
- **THEN** the prompt shows the full expanded body in the scrollable viewport
- **THEN** the permission request remains unanswered

#### Scenario: User collapses an expanded request

- **WHEN** the user activates the collapse control on an expanded permission body
- **THEN** the prompt returns to its collapsed presentation
- **THEN** the permission request remains unanswered

### Requirement: Lua plugins can supply the permission prompt body

The host SHALL provide a reserved `ui.permission_prompt` UI slot whose default is the built-in prompt body. A layer SHALL receive the read-only request and layout context and MAY return a replacement body, modify the previous body, or return nothing to defer to the chain. A layer's body SHALL render only inside the host-owned body viewport.

#### Scenario: Plugin renders a custom body

- **WHEN** a plugin layer on `ui.permission_prompt` returns a styled body for a request
- **THEN** the prompt renders that body inside the host-owned body viewport
- **THEN** the host's header, notices, and answer hints still render around it

#### Scenario: Plugin defers to the default

- **WHEN** no layer wraps `ui.permission_prompt`, or a layer returns nothing or `prev`
- **THEN** the prompt renders the built-in body

#### Scenario: Plugin body participates in scrolling and expansion

- **WHEN** a plugin returns a body taller than the available viewport
- **THEN** the host's scroll and expand controls operate on that body the same way as on the built-in body

### Requirement: Permission prompt view receives read-only request context

The `ui.permission_prompt` chain SHALL receive read-only request data including the tool, input, scopes, reason, subagent identity, session identity, queue state, and project-answer state, plus layout context including width, available rows, and expanded state. A layer SHALL NOT mutate the request, the prompt state, or its answer.

#### Scenario: View reads request metadata

- **WHEN** a `ui.permission_prompt` layer receives a request
- **THEN** it can read the tool, input, scopes, reason, subagent identity, session identity, queue state, and project-answer state

#### Scenario: View reads layout context

- **WHEN** the prompt renders or resizes or the user toggles expansion
- **THEN** the `ui.permission_prompt` chain receives the current width, available rows, and expanded state

### Requirement: Permission prompt view content is gated by session_read

A `ui.permission_prompt` layer SHALL receive content fields such as input and scopes only when the plugin holds `session_read`. Without `session_read`, content fields SHALL be redacted while structural metadata remains available, and the host SHALL warn once per plugin.

#### Scenario: Plugin with session_read sees content

- **WHEN** a plugin holding `session_read` layers `ui.permission_prompt`
- **THEN** it receives the request input and scopes

#### Scenario: Plugin without session_read gets redacted content

- **WHEN** a plugin without `session_read` layers `ui.permission_prompt`
- **THEN** it receives structural metadata with input and scopes redacted
- **THEN** the host warns once for that plugin

### Requirement: View failures fall back to the built-in body

A `ui.permission_prompt` layer that throws, returns an invalid body, exceeds its synchronous time budget, or tries to await work SHALL NOT break the prompt. The host SHALL log the failure and render the built-in body for that request.

#### Scenario: Layer throws during rendering

- **WHEN** a `ui.permission_prompt` layer throws while producing a body
- **THEN** the prompt renders the built-in body
- **THEN** the permission request remains answerable

#### Scenario: Layer times out

- **WHEN** a `ui.permission_prompt` layer fails to return within its budget
- **THEN** the prompt renders the built-in body
- **THEN** the permission request remains answerable

### Requirement: Permission prompt decisions and interaction stay host-owned

Decisions, rule recording, answer keys, confirmation steps, deny editing, queueing, cancellation, keyboard ownership, scrolling, expansion mechanics, and panel layout SHALL remain host-owned and SHALL NOT be available to `ui.permission_prompt` layers. The existing `permission.prompt` decision slot SHALL remain separate and unchanged.

#### Scenario: Custom view cannot answer or bypass confirmation

- **WHEN** a `ui.permission_prompt` layer renders a custom body
- **THEN** only the host handles answer keys and confirmation steps
- **THEN** the layer cannot record rules or answer the request

#### Scenario: Escalated and rule-based prompts follow existing semantics

- **WHEN** a prompt is an escalated call or a rule-recording answer is chosen
- **THEN** existing decision, rule, and project-trust behavior is unchanged

### Requirement: Permission prompt views are display-only

Permission prompt view customization SHALL apply only to the TUI presentation. It SHALL NOT change provider requests, session files, headless or print output, ACP or SDK permission behavior, telemetry semantics, or the decisions produced by the permission manager.

#### Scenario: Non-TUI frontends are unchanged

- **WHEN** a permission prompt is handled through ACP, SDK mode, or a headless run
- **THEN** `ui.permission_prompt` layers do not alter or render that prompt
- **THEN** permission decisions and outputs match behavior without the layer
