# Spec Delta

## Purpose

Lets the permission prompt show the exact command and working directory a tool will execute when that form can be determined before display, without changing permission scopes, rules, or authorization.

## ADDED Requirements

### Requirement: Permission prompt shows the effective execution form

When a tool can determine the exact command, working directory, or other execution form it will use before the prompt is shown, the permission prompt SHALL present that effective form and SHALL indicate when it differs from the authorized input. When no effective form is available, the prompt SHALL show the authorized input as before.

#### Scenario: Leading cd becomes workdir and tail command

- **WHEN** a prompted bash command starts with a supported `cd <dir> && <tail>`
- **THEN** the prompt shows `<tail>` as the effective command and `<dir>` as the workdir
- **THEN** the prompt marks the command as rewritten

#### Scenario: Rewritten command is shown

- **WHEN** a prompted bash command is rewritten by the enabled rtk rewrite helper
- **THEN** the prompt shows the rewritten command as the effective command
- **THEN** the prompt marks the command as rewritten

#### Scenario: No effective change

- **WHEN** a prompted tool produces no effective change from its authorized input
- **THEN** the prompt shows the authorized input without a rewritten indicator

#### Scenario: Projection unavailable

- **WHEN** a prompted tool provides no effective execution form
- **THEN** the prompt shows the authorized input
- **THEN** the call can still be answered normally

### Requirement: Input-hook rewrites remain the authorized input

Tool input-hook rewrites and escalations SHALL remain the authorized input for scope computation, permission checks, rule matching, and execution. An effective-command projection SHALL be derived from that authorized input and SHALL NOT replace it for authorization or decisions.

#### Scenario: Hook rewrite is both authorized and projected

- **WHEN** a tool input hook rewrites a call and the call needs a prompt
- **THEN** permission scopes and rules are computed from the rewritten authorized input
- **THEN** the effective projection is derived from the same rewritten input

#### Scenario: Escalated rewrite stays authorized

- **WHEN** a tool input hook returns a rewritten call together with an escalation reason
- **THEN** the prompt shows the escalation reason and the projection derives from the rewritten input
- **THEN** authorization uses the rewritten input and its scopes

### Requirement: Effective-command projection is display-only

The effective-command projection SHALL NOT affect permission scopes, allow rules, rule generalization, session or persisted rules, `permission.prompt` decisions, queued answers, or authorization. Saving an allow or deny rule SHALL record the authorized scopes, never projected commands, workdirs, descriptions, or metadata.

#### Scenario: Saved rules use authorized scopes

- **WHEN** a user chooses allow session, allow always, or deny always on a prompt with a rewritten effective command
- **THEN** session and persisted rules record the authorized scopes
- **THEN** no rule contains the projected command, workdir, description, or metadata

#### Scenario: Projection cannot change a decision

- **WHEN** the same authorized input is prompted with and without a display projection, or with a different projection
- **THEN** scope checks, allow scopes, decisions, and recorded rules are identical

#### Scenario: Decision slot is unchanged

- **WHEN** a `permission.prompt` layer inspects or answers a prompted call
- **THEN** it receives the authorized request data without the display projection
- **THEN** its decision behavior matches the behavior without a projection

### Requirement: Projection is computed only when a prompt is needed

The host SHALL invoke a tool's optional display projection at most once per call, only after permission checks establish that a user prompt is required and no rule, YOLO, plugin decision, or unattended path settles the call. Auto-allowed, denied, plugin-answered, and unattended calls SHALL NOT compute a projection.

#### Scenario: Auto-allowed call skips projection

- **WHEN** an allow rule, builtin default, plan-file allow, or YOLO lets a call run without prompting
- **THEN** the tool's display projection is not invoked

#### Scenario: Plugin-answered call skips projection

- **WHEN** a `permission.prompt` layer allows or denies the call
- **THEN** the tool's display projection is not invoked
- **THEN** the prompt does not open

#### Scenario: Prompted call computes once

- **WHEN** a call still needs a user prompt after checks and pre-prompt layers
- **THEN** the display projection is invoked once before the permission request is emitted
- **THEN** queueing, resizing, expansion, theme changes, and plugin view re-renders reuse the computed projection

#### Scenario: Unattended call skips projection

- **WHEN** no one can answer the prompt, as in a headless or background call
- **THEN** the call is denied as before without invoking the display projection

### Requirement: Projection is bounded with safe fallback

Display projection SHALL run off the UI thread under a bounded timeout that respects call cancellation and existing configuration and output-mode behavior. On timeout, failure, cancellation, invalid result, or unsupported tool, the prompt SHALL show the authorized input, the failure SHALL be logged, and the prompt SHALL remain answerable without changing the call's decision.

#### Scenario: Projection times out or fails

- **WHEN** a tool's display projection exceeds its budget, throws, or returns an invalid value
- **THEN** the prompt shows the authorized input
- **THEN** the failure is logged and the prompt remains answerable
- **THEN** execution follows the tool's normal rewrite path

#### Scenario: Slow projection does not block the UI

- **WHEN** a display projection performs subprocess or IO work
- **THEN** that work runs outside the UI thread
- **THEN** the prompt appears with fallback data within the projection budget

#### Scenario: Call cancelled during projection

- **WHEN** a call is cancelled or moved while its display projection is running
- **THEN** the projection is abandoned and no prompt is emitted for the cancelled call
- **THEN** a late projection result is ignored

#### Scenario: Configuration disables rewriting

- **WHEN** the rewrite helper is disabled by configuration or the output mode is full
- **THEN** the projection does not apply that rewrite
- **THEN** the prompt shows the command that will run

### Requirement: Displayed effective form matches execution when projected

Whenever a projection is produced for a prompted call, execution SHALL reuse the projected effective command and workdir without recomputing the tool's rewrite, so the displayed effective form is exactly what runs. When no projection was produced, execution SHALL follow its existing rewrite path unchanged.

#### Scenario: rtk rewrite runs once and matches the prompt

- **WHEN** a prompted bash call is rewritten through rtk and the projection succeeds
- **THEN** the command shown in the prompt is the command passed to execution
- **THEN** the rewrite helper is invoked once for that call, not again in the handler

#### Scenario: Leading cd matches execution

- **WHEN** a prompted bash call strips a leading `cd <dir> &&` into a workdir and the projection succeeds
- **THEN** the workdir and tail command shown in the prompt are the workdir and command executed

#### Scenario: Projection unavailable falls back to normal execution

- **WHEN** a prompted bash call has no projection because of timeout or failure
- **THEN** the prompt showed the authorized input
- **THEN** execution performs its normal cd and rewrite handling

#### Scenario: Prompt-time changes do not diverge from display

- **WHEN** tool rewrite configuration changes while the prompt is open after a projection was produced
- **THEN** the call still executes the projected command and workdir shown to the user

### Requirement: Effective-command projection reaches prompt consumers additively

Prompt request data SHALL carry the optional projection, containing effective command, workdir, description, rewritten indicator, and bounded metadata, additively with defaults across the permission event, shared prompt model, UI view request, and Lua `ui.permission_prompt` request. Existing payloads and consumers SHALL remain compatible.

#### Scenario: Lua view reads projection with session_read

- **WHEN** a Lua `ui.permission_prompt` layer holds `session_read` and a projection exists
- **THEN** its `req` exposes the effective command, workdir, description, rewritten indicator, and metadata

#### Scenario: Older payload has no projection

- **WHEN** a permission request payload without projection data is decoded
- **THEN** it is treated as having no projection and the prompt falls back to the authorized input

#### Scenario: Missing or unknown projection fields are tolerated

- **WHEN** a projection omits optional fields or includes unknown metadata keys
- **THEN** the prompt renders the known fields and ignores the rest without failing

#### Scenario: Built-in prompt renders projection

- **WHEN** the host renders its built-in permission prompt body for a request with a projection
- **THEN** it shows the effective command and workdir and indicates when the form was rewritten

#### Scenario: Non-TUI frontends ignore projection

- **WHEN** a permission request is handled through ACP, SDK, print, or headless mode
- **THEN** the additive projection does not change its prompt, decision, or output

### Requirement: Projection content is gated by session_read

The display projection SHALL be treated as prompt content. A Lua `ui.permission_prompt` layer SHALL receive the projection fields only when it holds `session_read`; without it those fields SHALL be withheld, `redacted` SHALL be true, and the host SHALL warn once per plugin, matching `input` and `scopes`.

#### Scenario: Plugin without session_read gets redacted projection

- **WHEN** a plugin without `session_read` layers `ui.permission_prompt` on a request with a projection
- **THEN** the projection fields are withheld from its `req`
- **THEN** `redacted` is true and the host warns once for that plugin

#### Scenario: Host user still sees effective form

- **WHEN** a plugin without `session_read` layers the prompt and defers to the built-in body
- **THEN** the user-facing prompt still shows the effective execution form from the host

### Requirement: Request-bound projection data never leaks across requests

Each prompt request SHALL own its projection bound to that request and queue entry. Late projection work from a cancelled, answered, moved, or superseded call SHALL NOT be emitted, displayed on another request, reused for another call, or executed.

#### Scenario: Queued prompts keep their own projections

- **WHEN** two prompted calls with different projections queue behind each other
- **THEN** each prompt shows its own effective execution form when it reaches the front
- **THEN** none shows the other request's projection

#### Scenario: Advancing the queue drops stale view data

- **WHEN** a prompt is answered or cancelled while a Lua view request for it is in flight
- **THEN** a late view reply for the old request does not replace the next request's body or projection

#### Scenario: Cancelled call's projection is not executed

- **WHEN** a call is cancelled or moved after its projection completes but before its prompt is answered
- **THEN** the projection is discarded with that call and never runs under another call
