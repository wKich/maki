# transcript Specification

## Purpose

Controls how the TUI transcript presents agent activity, including compact folding
of thinking and tool runs, the summary they render, and how users reveal details.

## Requirements

### Requirement: Compact transcript setting

The TUI SHALL support a compact transcript presentation, off by default.
`ui.compact_transcript = true` SHALL enable it at startup, and it SHALL apply to
every chat, including subagent tabs.

#### Scenario: Default
- **WHEN** `ui.compact_transcript` is unset or false
- **THEN** every chat renders individual thinking and tool rows

#### Scenario: Configured compact transcript
- **WHEN** `ui.compact_transcript = true`
- **THEN** every chat renders in compact mode from startup

#### Scenario: Subagent tabs follow the setting
- **WHEN** a subagent tab opens while `ui.compact_transcript` is true
- **THEN** that tab renders in compact mode as well

### Requirement: Activity runs fold in compact mode

In `compact` mode, every maximal contiguous run of thinking messages and tool
messages SHALL render as one activity summary row instead of one row per message.
The summary SHALL stand in the same position as the run it replaces.

#### Scenario: Thinking and tools between text
- **WHEN** a turn streams thinking, then two tool calls, then assistant text
- **THEN** the thinking and both tool calls render as one summary row above the
  assistant text

#### Scenario: Consecutive tool calls
- **WHEN** several tool calls appear with no visible message between them
- **THEN** they share one summary row

#### Scenario: Single item
- **WHEN** a run contains one thinking block or one tool call
- **THEN** it still folds into a summary row

#### Scenario: Streaming reasoning
- **WHEN** a thinking block is still streaming and has not become a message yet
- **THEN** it joins the last run's summary with a spinner instead of rendering as
  separate reasoning rows, unless that run is expanded

#### Scenario: Compact mode off
- **WHEN** `ui.compact_transcript` is false
- **THEN** thinking and tool calls render as individual rows as they do today

### Requirement: Visible messages bound runs

User messages, assistant text, notices other than background task results,
compaction notices, errors, done messages, `question` tool calls, and moved or
background `task` rows SHALL remain visible in compact mode and SHALL end the
current activity run. A notice that reports how a background task ended SHALL
fold into the activity run that precedes it without ending that run.

#### Scenario: Assistant text splits batches
- **WHEN** a tool batch, assistant text, and another tool batch occur in one turn
- **THEN** two summary rows render with the text between them

#### Scenario: Notice splits a run
- **WHEN** a notice such as a compaction result appears between tool calls
- **THEN** the notice stays visible and the tools on either side render in
  separate summary rows

#### Scenario: Background task result joins its run
- **WHEN** a notice such as `Background bash finished: ...` appears right after
  tool activity
- **THEN** it folds into that run's summary, the summary keeps the run's counts,
  and expanding the run shows the notice again

#### Scenario: Background task result without a run keeps its row
- **WHEN** a background task result notice appears after assistant text or
  before any activity
- **THEN** the notice keeps its own row

#### Scenario: The next activity joins the same run
- **WHEN** tools run after a background task result notice
- **THEN** they render in the same summary row the notice folded into

#### Scenario: Question stays visible
- **WHEN** the agent calls the `question` tool
- **THEN** its row stays visible, it is not counted in any summary, and the
  following tools start a new run

#### Scenario: Background task stays visible
- **WHEN** a running `task` call moves to the background
- **THEN** its row stays visible with its badge, and the tools before and after
  it render in separate summary rows

### Requirement: Summary reports finished activity counts

The summary SHALL list counts of finished work in this order: commands, edits,
thoughts, reads, tools, instructions. Categories with a zero count SHALL be
omitted. Singular and plural forms SHALL be used correctly. A tool counts once its
status is no longer in progress, and a thinking block counts once its message
exists or while it is still streaming into its run. Instructions SHALL be counted as distinct loaded files within the run.

#### Scenario: Mixed activity
- **WHEN** a run contains two `bash` calls, one edit, three thinking blocks, four
  `read` calls, and two other tools
- **THEN** the summary reads `2 commands, 1 edit, 3 thoughts, 4 reads, 2 tools`

#### Scenario: Singular forms
- **WHEN** a run contains one command and one read
- **THEN** the summary reads `1 command, 1 read`

#### Scenario: Running work is not counted
- **WHEN** a run contains one finished read and two tools still in progress
- **THEN** the summary counts only the finished read

#### Scenario: Distinct instruction files
- **WHEN** two folded tools load the same instruction file and one folded tool
  loads a different one
- **THEN** the summary reports `2 instructions`

### Requirement: Summary state reflects progress

A collapsed summary SHALL show maki's green dot when every item is finished, a
spinner while work is running, and a red dot when any item failed. While the run
is busy, its counts SHALL be followed by the live activity detail when they fit
together; otherwise the summary SHALL show the live activity detail alone. When
nothing in the run has finished, the summary SHALL show a spinner and the live
activity detail instead of counts. An expanded summary SHALL show `−` and no live
detail.

#### Scenario: Nothing finished yet
- **WHEN** a run contains only tools that are still running
- **THEN** the summary shows a spinner and the latest busy row's header, with no
  counts

#### Scenario: Work in progress after a finish
- **WHEN** a run has one finished read and one running tool
- **THEN** the summary shows the read count, a spinner, and the live activity
  detail for the running tool

#### Scenario: Failure
- **WHEN** any tool in the run failed
- **THEN** the collapsed summary shows a red dot

#### Scenario: Expanded
- **WHEN** the user expands the run
- **THEN** the summary shows `−`, keeps its counts, and shows no live detail

#### Scenario: Settled
- **WHEN** every item in the run has finished and no thought is streaming into it
- **THEN** the summary shows the green dot and counts only

### Requirement: Users expand and collapse a run

Clicking a summary row SHALL expand the run to the individual rows that compact
mode replaced; clicking it again SHALL collapse it. The summary SHALL remain on the
row the user clicked. When the transcript is pinned to the bottom, expanding SHALL
release the pin so the summary does not scroll away.

#### Scenario: Expand
- **WHEN** the user clicks a collapsed summary
- **THEN** the thinking and tool rows appear below it with the same per-row
  collapse behavior they have in full mode

#### Scenario: Collapse
- **WHEN** the user clicks an expanded summary
- **THEN** its rows disappear and only the summary remains

#### Scenario: Summary stays anchored
- **WHEN** the user expands a summary while the transcript is scrolled to the
  bottom
- **THEN** the summary stays on the clicked row and auto-scroll stops following
  the bottom

#### Scenario: New activity joins the run
- **WHEN** new thinking or tool messages arrive for the last run
- **THEN** an expanded run shows them as new rows and a collapsed run updates its
  summary

### Requirement: Search reaches folded activity

Transcript search SHALL match text inside folded rows. Selecting a match that
belongs to a folded run SHALL expand that run and navigate the transcript to it.

#### Scenario: Hidden tool output matches
- **WHEN** the user searches for text that exists only in a folded tool's output
- **THEN** the search results include the match

#### Scenario: Select a folded match
- **WHEN** the user selects a search match inside a folded run
- **THEN** the run expands and the transcript scrolls to that run

### Requirement: Summary keeps turn usage visible

When a folded row carries the turn's usage stamp, the collapsed summary SHALL show
that usage so hiding the row does not hide the turn's cost.

#### Scenario: Usage on the last folded tool
- **WHEN** the turn usage is stamped on a tool inside a collapsed run
- **THEN** the summary shows that usage right-aligned

### Requirement: Compact mode is display-only

Turning on compact mode SHALL NOT change the messages sent to the provider, the
session file contents, headless or print output, or ACP behavior.

#### Scenario: Provider request unchanged
- **WHEN** the same session runs in `full` and `compact` modes
- **THEN** the provider receives the same messages and tool definitions

#### Scenario: Session export unchanged
- **WHEN** a session is saved in compact mode
- **THEN** its stored messages are byte-identical to the same session in full mode

### Requirement: Live activity detail

A collapsed summary SHALL show the run's latest running tool on one truncated
line, after its counts or alone when the counts and detail cannot share the row.
A tool SHALL be labeled with its name and header. A streaming thought SHALL NOT
supply detail text; it changes only the counts and the status marker.

#### Scenario: Detail follows counts
- **WHEN** a run has one finished read and one running bash call
- **THEN** the summary shows `1 read · bash> ...` on its counts row

#### Scenario: A thought adds no detail text
- **WHEN** a thought is streaming into the run
- **THEN** none of its text reaches the summary, which counts it and shows the
  latest running tool, if any

#### Scenario: Latest running tool wins
- **WHEN** several tools are running in the same run
- **THEN** the detail shows the one that started most recently

#### Scenario: Long detail truncates
- **WHEN** the counts and live detail do not fit on one row
- **THEN** the detail ends in an ellipsis and the summary stays one row

#### Scenario: Narrow row keeps the activity
- **WHEN** the row is too narrow for the counts and a readable detail together
- **THEN** the summary shows the live detail alone while the run is busy

#### Scenario: Styling
- **WHEN** a collapsed summary shows counts and a live detail
- **THEN** the counts and the `tool (+N)>` prefix use the tool color, the header
  text after the prefix uses secondary/dim styling, and the status marker keeps
  its spinner or success/error color

#### Scenario: Expanded run
- **WHEN** the user expands the run while its work is running
- **THEN** the summary shows no live detail and the running rows are visible

### Requirement: Parallel tool indicator

A running tool label SHALL include `(+N)` between the tool name and `>` when `N`
other tools in the same run are also running. An `N` of zero SHALL omit the
suffix. `bash` SHALL show its raw command when the input carries one and fall back
to its header otherwise.

#### Scenario: Parallel tools
- **WHEN** a run has three tools running and the latest one is a bash call
- **THEN** its label reads `bash (+2)> ...`

#### Scenario: Sole running tool
- **WHEN** the run has only one running tool
- **THEN** its label has no `(+N)` suffix

#### Scenario: Bash command
- **WHEN** a running bash call's raw input has a command
- **THEN** the detail shows that command rather than its description

#### Scenario: Missing raw command
- **WHEN** a running bash call has no raw command, such as an older restored row
- **THEN** the detail falls back to its header

### Requirement: Streaming thoughts add no detail text

A streaming thought SHALL NOT rewrite the live detail. It SHALL change the
counts and the status marker once, when it starts, and its text SHALL reach the
transcript only when the thought is flushed. Tool start, finish, and
background-outcome events SHALL update the detail immediately.

#### Scenario: Streaming thought
- **WHEN** a thought streams into a run
- **THEN** the summary counts it and spins, and names the latest running tool
  when one exists

#### Scenario: Flushed thought
- **WHEN** the thought flushes into a message
- **THEN** its text appears in the transcript and never in the summary

#### Scenario: Tool events are immediate
- **WHEN** a tool starts, finishes, or receives a background outcome
- **THEN** the detail and its `(+N)` count update immediately
