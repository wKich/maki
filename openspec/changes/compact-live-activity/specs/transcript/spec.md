# Spec Delta

## MODIFIED Requirements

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

## ADDED Requirements

### Requirement: Live activity detail

A collapsed summary SHALL show the run's current activity on one truncated line
in secondary/dim styling, after its counts or alone when the counts and detail
cannot share the row. A streaming thought that belongs to the run SHALL win over
any running tool; otherwise the latest running tool SHALL be shown. A tool SHALL
be labeled with its name and header, and a thought with `thinking> ` plus its
latest visible line.

#### Scenario: Detail follows counts
- **WHEN** a run has one finished read and one running bash call
- **THEN** the summary shows `1 read · bash> ...` on its counts row

#### Scenario: Thought wins over a tool
- **WHEN** a thought is streaming into the run while a tool is running
- **THEN** the summary shows the `thinking> ` detail instead of the tool label

#### Scenario: Latest running tool wins
- **WHEN** several tools are running in the same run
- **THEN** the detail shows the one that started most recently

#### Scenario: Long detail truncates
- **WHEN** the counts and live detail do not fit on one row
- **THEN** the detail ends in an ellipsis and the summary stays one row

#### Scenario: Narrow row keeps the activity
- **WHEN** the row is too narrow for the counts and a readable detail together
- **THEN** the summary shows the live detail alone while the run is busy

#### Scenario: Dim styling
- **WHEN** a collapsed summary shows counts and a live detail
- **THEN** both use secondary/dim styling while the status marker keeps its
  spinner or success/error color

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

### Requirement: Live detail updates are throttled

The live detail SHALL refresh at most once per approximately 100ms while text
streams, and SHALL apply one final refresh after the last change. Tool start,
finish, and background-outcome events SHALL update immediately.

#### Scenario: Streaming text is throttled
- **WHEN** thought text streams faster than the refresh interval
- **THEN** the detail rebuilds at most once per interval, not per token

#### Scenario: Trailing refresh
- **WHEN** the last change lands between two refresh intervals
- **THEN** one more refresh shows it without waiting for another token

#### Scenario: Tool events are immediate
- **WHEN** a tool starts, finishes, or receives a background outcome
- **THEN** the detail and its `(+N)` count update without the throttle delay
