# Spec Delta

## MODIFIED Requirements

### Requirement: Compact transcript setting

The TUI SHALL support a compact transcript presentation, off by default.
`ui.compact_transcript = true` SHALL select the bundled `maki.compact` view at
startup. `ui.transcript_view` SHALL select a named view and take precedence over
the boolean. The selection SHALL apply to every chat, including subagent tabs.

#### Scenario: Default
- **WHEN** `ui.compact_transcript` is unset or false and `ui.transcript_view` is unset
- **THEN** every chat renders individual thinking and tool rows

#### Scenario: Configured compact transcript
- **WHEN** `ui.compact_transcript = true` and `ui.transcript_view` is unset
- **THEN** every chat renders the bundled compact view from startup

#### Scenario: Configured custom view
- **WHEN** `ui.transcript_view = "user.quiet"` and `ui.compact_transcript = true`
- **THEN** every chat renders through `user.quiet`

#### Scenario: Configured off
- **WHEN** `ui.transcript_view = "none"`
- **THEN** every chat renders individual thinking and tool rows

#### Scenario: Subagent tabs follow the setting
- **WHEN** a subagent tab opens while a transcript view is selected
- **THEN** that tab renders through the same view

### Requirement: Compact mode is display-only

Turning on compact mode, switching transcript views, or registering a view SHALL
NOT change the messages sent to the provider, the session file contents,
headless or print output, or ACP behavior.

#### Scenario: Provider request unchanged
- **WHEN** the same session runs in `full` and `compact` modes or through different views
- **THEN** the provider receives the same messages and tool definitions

#### Scenario: Session export unchanged
- **WHEN** a session is saved with a transcript view active
- **THEN** its stored messages are byte-identical to the same session with no view

## ADDED Requirements

### Requirement: Bundled compact view

The compact behavior described in this capability SHALL be provided by the
bundled `maki.compact` transcript view. A custom view MAY group and summarize
differently; the requirements in this capability describe the bundled view, not
every view.

#### Scenario: Compact mode selects the bundled view
- **WHEN** `ui.compact_transcript = true`
- **THEN** the active view is `maki.compact`

#### Scenario: Custom view replaces compact
- **WHEN** `ui.transcript_view = "user.quiet"`
- **THEN** the transcript uses `user.quiet` and the bundled compact behavior does
  not apply

### Requirement: Runtime transcript view toggle

The TUI SHALL let the user toggle the active view off and on, select a named
view, turn views off, and list the registered views. The selection SHALL apply
to every chat and SHALL NOT be written to the session file.

#### Scenario: Toggle off and on
- **WHEN** the user runs `/transcript`
- **THEN** the active view turns off, and running it again restores the last
  selected view

#### Scenario: Select a named view
- **WHEN** the user runs `/transcript user.quiet`
- **THEN** every chat renders through `user.quiet`

#### Scenario: Turn views off
- **WHEN** the user runs `/transcript off`
- **THEN** every chat renders the full transcript

#### Scenario: List views
- **WHEN** the user runs `/transcript list`
- **THEN** the TUI lists the registered view names and marks the active one

#### Scenario: Lua action
- **WHEN** a plugin calls `maki.ui.action("transcript_toggle")`
- **THEN** the same toggle runs

#### Scenario: Missing view
- **WHEN** the user selects a view that is not registered
- **THEN** every chat renders the full transcript and the host warns
