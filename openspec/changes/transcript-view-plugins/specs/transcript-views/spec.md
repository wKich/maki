# Spec Delta

## Purpose

Lets Lua plugins define how the transcript groups rows and renders collapsed
summaries, while the host keeps scrolling, search, expansion, selection, and
streaming behavior.

## ADDED Requirements

### Requirement: View registration

`maki.api.register_transcript_view` SHALL register a named transcript layout
provider. It SHALL require a non-empty name without dots and a `layout`
function. The host SHALL namespace the full name by plugin, commit the
registration when the plugin finishes loading, replace it on reload, and remove
it on unload. A duplicate full name SHALL be rejected.

#### Scenario: Register from init.lua

- **WHEN** `init.lua` calls `register_transcript_view({ name = "quiet", layout = fn })`
- **THEN** the full name is `user.quiet`

#### Scenario: Register from a package

- **WHEN** a package named `acme` registers a view named `quiet`
- **THEN** the full name is `acme.quiet`

#### Scenario: Invalid name

- **WHEN** the name is empty or contains a dot
- **THEN** registration fails and the view is not available

#### Scenario: Reload replaces the view

- **WHEN** the owning plugin reloads and registers the same name with a new layout
- **THEN** the new layout is used and the old one is gone

#### Scenario: Unload removes the view

- **WHEN** the owning plugin unloads
- **THEN** the view is no longer available and an active selection of it falls
  back to the full transcript

### Requirement: Row list and identity

`layout` SHALL receive a lazy, 1-based row list covering the rows from
`ctx.start`. `rows[1].index` SHALL equal `ctx.start`, and every row SHALL carry
an absolute `index`. The provider SHALL be able to read any row in the received
list without the host materializing the rest of the transcript.

#### Scenario: Full layout

- **WHEN** the host requests a full layout
- **THEN** `ctx.start` is `1` and `rows[1].index` is `1`

#### Scenario: Suffix layout

- **WHEN** the host requests a layout for rows after a change
- **THEN** `rows[1].index` equals `ctx.start` and later rows keep their absolute
  indices

#### Scenario: Lazy row access

- **WHEN** the provider reads only the last row of the list
- **THEN** the host does not materialize every earlier row as a Lua table

### Requirement: Row metadata

A row SHALL expose `kind` (`user`, `assistant`, `thinking`, `tool`, `notice`,
`error`, `done`, or `plugin_item`). A tool row SHALL expose `tool`, `status`,
`running`, and `failed`. A row SHALL expose `header`, `command`, `annotation`,
`path`, `diff` added and removed counts, `lines`, `instructions`, `usage`,
`timestamp`, `task_end`, and `background` when the host has them. Rows SHALL NOT
expose full message or tool output bodies.

#### Scenario: Running bash row

- **WHEN** a row is a running `bash` call with a raw command
- **THEN** the row has `kind = "tool"`, `tool = "bash"`, `running = true`, a
  `command`, and a `header`

#### Scenario: Finished notice

- **WHEN** a row is a background task result notice
- **THEN** the row has `kind = "notice"` and `task_end` set to the outcome

#### Scenario: No body text

- **WHEN** a row is a tool call with a large output
- **THEN** the row carries metadata such as `lines` and `annotation` but not the
  output text

### Requirement: Layout context

`layout` SHALL receive `ctx` with `start`, `width`, `reason`, `live_thinking`,
`session_id`, `task_id`, and `ctx:is_expanded(group_id)`. `width` SHALL be the
body columns available after the gutter. The host SHALL report `reason` as one
of `load`, `append`, `update`, `resize`, `toggle`, `select`, or `theme`.

#### Scenario: Width excludes the gutter

- **WHEN** a group returns a gutter span
- **THEN** `ctx.width` is the number of columns available to the group body

#### Scenario: Expanded group

- **WHEN** the user expands a group
- **THEN** `ctx:is_expanded` is true for that group id

#### Scenario: Subagent transcript

- **WHEN** the transcript belongs to a subagent
- **THEN** `ctx.task_id` names the subagent and is nil for the main chat

### Requirement: Layout result

`layout` SHALL be synchronous and pure and SHALL return nil to decline or an
ordered list of `message` and `group` items covering exactly the received rows.
A `message` item SHALL name an absolute row index. A `group` item SHALL have a
non-empty unique id, inclusive absolute `first` and `last`, a Buf `body`, and an
optional gutter span. Items SHALL be in transcript order and SHALL NOT overlap.
`custom` items SHALL be reserved and SHALL be invalid in v1.

#### Scenario: Pass-through message

- **WHEN** the provider returns a `message` item for row 7
- **THEN** the host renders row 7 with the built-in message or tool renderer

#### Scenario: Group hides a range

- **WHEN** the provider returns a group with `first = 3` and `last = 6`
- **THEN** the host draws the group summary instead of rows 3 through 6

#### Scenario: Decline

- **WHEN** `layout` returns nil
- **THEN** the host renders the full transcript for that call

#### Scenario: Invalid coverage

- **WHEN** the items omit a received row, repeat a row, or overlap ranges
- **THEN** the host rejects the layout and falls back to the full transcript

#### Scenario: Reserved custom item

- **WHEN** `layout` returns an item with `kind = "custom"`
- **THEN** the host rejects the layout in v1

### Requirement: Group summary rendering

A group `body` SHALL be a Buf of styled lines built for `ctx.width`. The host
SHALL snapshot the Buf when `layout` returns. Named styles SHALL follow the
active theme; inline colors SHALL remain as given. The provider SHALL render the
whole summary row, including counts, status marker, live detail, and usage; the
host SHALL NOT add any of them.

#### Scenario: Named style follows the theme

- **WHEN** the theme changes and the provider used a named style
- **THEN** the summary is drawn with the new theme style without another layout
  call

#### Scenario: Buf mutation after return

- **WHEN** the provider mutates the Buf after `layout` returns
- **THEN** the transcript does not change until the next layout call

#### Scenario: Usage is provider-owned

- **WHEN** the group contains a row carrying a turn usage stamp
- **THEN** the provider decides whether and how the summary shows it

### Requirement: Host-owned expansion and interaction

Clicking a group summary SHALL toggle expansion and SHALL re-run layout for that
group's suffix. When it is expanded, the host SHALL insert the built-in rows for
`first..last`; the provider SHALL NOT return expanded rows. Search SHALL match
text in the hidden range and in the summary body, and selecting a match SHALL
expand the group and navigate to it. The host SHALL anchor the summary row and
release the bottom pin on expansion.

#### Scenario: Expand a group

- **WHEN** the user clicks a collapsed summary
- **THEN** the host draws the built-in rows for the group range below the summary

#### Scenario: Collapse a group

- **WHEN** the user clicks an expanded summary
- **THEN** the host hides the rows and leaves only the summary

#### Scenario: Search reaches hidden rows

- **WHEN** the user searches for text that exists only inside a folded row
- **THEN** the search finds the match, and selecting it expands the group and
  scrolls to it

#### Scenario: Expanded content is host-owned

- **WHEN** a group is expanded
- **THEN** the provider is not asked to render the individual rows

### Requirement: Host-owned streaming

Streaming assistant text and thinking SHALL remain host-owned. The host SHALL
NOT pass the streaming thought text to the provider. `ctx.live_thinking` SHALL
report that a thought is streaming. A group with `live = true` SHALL claim the
streaming thought, and the host SHALL hide its standalone thought row. An
expanded group SHALL show the thought row instead.

#### Scenario: Claim a streaming thought

- **WHEN** a thought streams and the last group returns `live = true`
- **THEN** the host hides the standalone thought row and the group summary shows
  the provider's spinner or count

#### Scenario: Expanded run shows the thought

- **WHEN** the last group is expanded while a thought streams
- **THEN** the host shows the thought row and does not claim it into the summary

#### Scenario: Thought text is not passed

- **WHEN** a thought streams into a run
- **THEN** the provider receives `live_thinking = true` but none of the thought
  text

### Requirement: Incremental layout

A view registered with `incremental = true` SHALL accept a suffix of rows
starting at `ctx.start`; it SHALL return items only for that suffix. The host
SHALL keep the layout before `ctx.start` and replace from `ctx.start`. The host
MAY call with the full transcript at any time, and the provider SHALL handle
both.

#### Scenario: Append extends a group

- **WHEN** a new row joins the last group
- **THEN** the host requests layout from that group's first row and replaces the
  group and everything after it

#### Scenario: Resize requests full layout

- **WHEN** the terminal width changes
- **THEN** the host requests a full layout with the new `ctx.width`

#### Scenario: Provider handles both shapes

- **WHEN** an incremental provider is selected, loaded, or resized
- **THEN** it produces a valid layout for both the full transcript and a suffix

### Requirement: Permission redaction

Without the `session_read` permission, the host SHALL redact row content fields
(`header`, `command`, `path`, `diff`, and `instructions`) and SHALL keep
structural fields and metadata. Registration SHALL still succeed, and the host
SHALL warn once for that plugin. With `session_read`, the provider SHALL receive
the content fields.

#### Scenario: No session_read

- **WHEN** a plugin without `session_read` registers a view
- **THEN** its rows expose kinds, tools, statuses, counts, and usage but not
  headers, commands, paths, diffs, or instruction paths

#### Scenario: Warn once

- **WHEN** the redacted view lays out repeatedly
- **THEN** the host warns once, not once per layout

#### Scenario: With session_read

- **WHEN** the plugin holds `session_read`
- **THEN** its rows include the content fields

### Requirement: Failure and fallback

A layout that throws, exceeds its deadline, or returns an invalid result SHALL
be logged and SHALL NOT leave a partial transcript. If a previous valid layout
exists, the host SHALL keep it while the failing call is reported; otherwise it
SHALL render the full transcript. A missing or unloaded active view SHALL render
the full transcript with a warning. Repeated failures SHALL disable the view for
the session.

#### Scenario: Layout throws

- **WHEN** `layout` raises an error
- **THEN** the host logs it and keeps the previous valid layout, or renders the
  full transcript when there is none

#### Scenario: Layout times out

- **WHEN** `layout` does not return within its deadline
- **THEN** the host logs it and falls back the same way

#### Scenario: Invalid items

- **WHEN** `layout` returns an out-of-range or overlapping layout
- **THEN** the host rejects it and falls back the same way

#### Scenario: Missing view

- **WHEN** the active view name is not registered
- **THEN** the host renders the full transcript and warns

### Requirement: View lifecycle and selection

The active view SHALL be selected by its full name. The host SHALL publish the
registered names. A view selected at startup or at runtime SHALL apply to every
chat, including subagent tabs. The active name SHALL survive `/reload` when the
same full name is registered again; otherwise the host SHALL fall back to the
full transcript.

#### Scenario: Reload keeps the active view

- **WHEN** the active plugin reloads and registers the same full name
- **THEN** the view stays active and the transcript re-lays out

#### Scenario: Reload removes the active view

- **WHEN** the active plugin reloads without registering the same full name
- **THEN** the host falls back to the full transcript and warns

#### Scenario: New tab inherits the view

- **WHEN** a new chat or subagent tab opens while a view is active
- **THEN** that tab renders through the same view

### Requirement: Views are display-only

Registering, selecting, changing, or removing a transcript view SHALL NOT change
the messages sent to the provider, the session file contents, headless or print
output, or ACP behavior. A view SHALL NOT mutate transcript messages or prompt
content.

#### Scenario: Provider request unchanged

- **WHEN** the same session runs with different views or with no view
- **THEN** the provider receives the same messages and tool definitions

#### Scenario: Session export unchanged

- **WHEN** a session is saved while a view is active
- **THEN** its stored messages are byte-identical to the same session with no view

#### Scenario: Headless run unchanged

- **WHEN** a session runs headless while a view is registered
- **THEN** no transcript layout is requested and the output is unchanged
