# Proposal

## Why

Compact transcripts show counts only once any item in a run finishes, so a
running tool, its parallel siblings, and a streaming thought's text disappear
until the run settles. The summary is also styled like primary content, so a
metadata row competes with the assistant's answer. A reader cannot tell what the
agent is doing now without expanding the run.

## What Changes

- A collapsed summary SHALL show a one-line live detail after its counts while
  the run is busy, or alone when the counts and detail cannot share the row:
  `● 10 commands, 11 thoughts, 1 read, 6 tools · bash (+2)> cargo nextest run -p maki-ui`.
- The detail SHALL be the streaming thought that belongs to the run when one
  exists, otherwise the latest running tool. The latest running tool wins over
  earlier ones.
- Tool labels SHALL use `{tool} (+N)> {header}`, where `N` is the number of other
  running tools in the same run. `N` of zero omits the suffix. `bash` shows its
  actual command when the raw input carries one and falls back to its header.
- A thought label SHALL show `thinking> ` plus the latest visible line of the
  stream.
- The detail SHALL update on a throttled cadence of about 100ms with a trailing
  flush. Tool start, finish, and background-outcome events SHALL still update
  immediately.
- The summary line, counts and detail together, SHALL use secondary/dim styling.
  The spinner, green/red marker, and right-aligned usage keep their current
  styling.
- The detail SHALL be truncated to fit on the summary's single row with an
  ellipsis; the `tool (+N)>` prefix is preserved when it fits.
- Counts-only summaries, expanded runs, full mode, search, and session output
  SHALL remain unchanged.
- Display-only: no agent, provider, session, config, or ACP changes.

## Capabilities

### New Capabilities

<!-- None. -->

### Modified Capabilities

- `transcript`: the busy summary gains a live activity detail, latest-tool
  precedence, the parallel `(+N)` indicator, dim styling, and throttled updates.
  The base capability is introduced by the active `compact-transcript` change;
  this change stacks on it and archives after that change.

## Impact

- `maki-ui`: `MessagesPanel` summary line and fold summary rebuild path, a live
  thought snippet accessor, a throttle in `tick`, summary width fitting, and
  tests.
- OpenSpec: depends on `compact-transcript` introducing
  `openspec/specs/transcript`.
- No new dependencies, config keys, session fields, or provider changes.
