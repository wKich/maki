# Design

## Context

See `proposal.md` for motivation and `specs/transcript/spec.md` for the behavior
contract.

The active `compact-transcript` change introduces the fold plan, the summary
segment, and the incremental cache. Its summary row is built by
`fold::summary_line` (`maki-ui/src/components/messages/fold.rs:154`). It already
switches to a busy label only while nothing has finished (`:170`) and otherwise
shows counts. A streaming thought only adds to the thought count
(`maki-ui/src/components/messages/mod.rs:1241`, `:1815`). The body uses
`palette.tool` (`fold.rs:183`), while thinking and notices use `tool_dim`.

Tool labels come from `header_label` (`maki-ui/src/components/tool_display.rs:944`),
which formats `{tool}> {first line}`. The first line is `DisplayMessage.text`;
for bash that is the plugin's description, not the command. The command is in
`DisplayMessage.tool_raw_input` (`maki-ui/src/components/mod.rs:401`) when live
or restored.

Summary updates are event-driven: tool start, finish, header changes, background
outcomes, and usage rebuild the summary. A streaming thought rebuilds it only
when the thought starts. `MessagesPanel::tick` already exists for pollers and
returns `Dirty`; while live the panel asks for the 80ms spinner cadence, so the
loop wakes even when no events arrive.

This change stacks on `compact-transcript`. The `transcript` capability does not
exist in the main specs until that change archives, so this delta's MODIFIED
requirement is expected to be archive-blocked until then. Archive
`compact-transcript` first.

## Goals / Non-Goals

**Goals:**

- Show the current activity on the existing counts row without adding a segment
  or a row.
- Pick the activity deterministically and show parallel tool breadth.
- Keep the summary exactly one row and keep its scroll, click, search, and usage
  behavior.
- Bound the continuous thought-text refresh without delaying discrete tool
  events.
- Make the summary recede visually while keeping the status marker readable.

**Non-Goals:**

- Command output tails, elapsed timers, or a second detail row.
- Showing the detail in expanded runs or full mode.
- Changing count categories, search corpus, session output, or config.
- Reading live Lua buffers to source labels.
- A `/transcript`-style runtime toggle.

## Decisions

### Live detail is part of the summary line

Build the detail as spans on the same `Line` the counts already use. The segment
keeps its fold key and one-row height, so scroll anchoring, click expansion,
search, and the right-aligned usage hook stay untouched.

A new segment or a second row would change the summary's height and the doc
positions that scroll and copy depend on. It would also need its own spacer,
click target, and anchor rules for no extra information.

Truncate the detail to the row instead of letting it wrap: the segment height is
measured by `wrap::total_rows`, so one extra word would silently turn the summary
into two rows.

### Selection and precedence

The live detail is selected in this order:

1. A streaming thought that belongs to the run.
2. The latest running tool in the run.
3. Nothing, which leaves counts only.

`FoldSummary.first_busy` becomes `last_busy`, updating on every running tool, so
the latest one wins. The existing "nothing finished" fallback changes from the
first busy row to the same latest busy row, and now shares one rule with the
detail.

A streaming thought belongs to the run through `contiguous_fold_key`
(`mod.rs:1228`): the last fold reaches the end of the messages and is not closed
by a task notice. This is the same check the live thought summary already uses.
A thought that does not belong to any open run uses the standalone live summary
pushed by `push_live_thought_summary`.

First busy was rejected because it shows the oldest parallel call, often the one
about to finish, while the newest call is the action the reader just watched
start.

### Tool and thought labels

Tool labels use a summary-specific prefix:

```text
{tool} (+N)> {header}
```

`N` is `summary.running - 1`: the other running tools folded into the same run.
Zero omits the suffix. The shown tool is excluded. Tools that are visible rows
(`question`, moved background `task`) are outside the run and are not counted.
A background bash call inside the run does count.

For `bash`, the header text is taken from the first line of
`tool_raw_input["command"]` when present, because the plugin header carries only
the human description. Missing raw input, or any other tool, falls back to
`header_label`. Reading the live `SharedBuf` header was considered and rejected:
it adds cross-thread snapshot reads, may not be registered yet at start, and
duplicates text the raw input already has.

The thought label is `thinking> ` plus the latest non-empty line of the stream.
`StreamingContent` gains a small accessor over the typewriter's full buffer. The
full buffer is used rather than the typewriter's visible prefix: compact mode
never draws the typed rows, so nothing advances the reveal, and the detail would
otherwise stay empty until the thought flushes. The latest line is trimmed;
markdown markers are left as written and the dim style keeps them quiet.

When a thought wins while a background tool is also running, the `(+N)` suffix
is not shown; it is defined on tool labels. This is rare because the agent
streams thoughts between tool batches. If it becomes confusing, a later change
can add a tool count to the thought label.

### Width and truncation

The summary body is one line. The builder first tries counts, a separator, and
the detail. It reserves the right-aligned usage width when a usage stamp exists.
If the detail gets at least a readable minimum (about 10 columns), it is
ellipsized to fit and the counts stay. If not, the counts are dropped for the
busy row and the detail gets the row after the spinner; counts return when the
run settles. That fallback matches the spec's "live activity detail alone" case
and keeps the current action visible on narrow terminals.

The `({n})>` prefix is kept intact when possible: fit the header text after it,
fall back to `{tool}>` if the suffix cannot fit, and drop the detail if even that
does not. The ellipsis helper in `plan_form.rs:341` already implements the
one-line, width-aware cut; hoist it to a shared location instead of duplicating
it.

Sanitize labels to one line: take the first line of a tool input, collapse
control whitespace, and trim. This keeps a multi-line bash command or a tab in a
header from breaking the row.

### Styling

Both the counts and the live detail use `palette.tool_dim`. The gutter marker
keeps `spinner`, `tool_success`, or `tool_error`; the usage keeps `timestamp`.
The `tool_bg` background still identifies the summary as activity, so the row
stays findable without competing with the assistant's answer.

Keeping counts in `palette.tool` was the conservative alternative. It preserves
the old emphasis but leaves the row as bright as primary content, which is the
problem this change addresses. If a theme's `tool_dim` is too low-contrast on
`tool_bg`, that is a theme value to adjust, not a reason to keep the bright
style.

### Throttled live updates

The only continuous source is the thought text. Discrete tool events keep
rebuilding immediately: they change counts and `N`, arrive once per call, and
are what the reader expects to see at once.

Thought updates use a throttle, not a trailing debounce. A trailing debounce
would hold the line still for as long as tokens keep arriving.

- `thinking_delta` marks the detail dirty. When the interval has elapsed since
  the last refresh it refreshes at once; otherwise it leaves the pending flag.
- `tick` refreshes a dirty detail once the interval has elapsed and reports
  `Dirty::YES`, so the trailing change lands without another token.
- The interval is a `const` of about 100ms.
- The first delta of a thought refreshes immediately, because it adds the
  thought and the spinner; only subsequent text is throttled.
- Flush, reset, expand/collapse, resize, and tool events refresh immediately and
  clear the pending flag.

No new cadence is needed: a busy run already asks for the 80ms spinner cadence,
and the elapsed check coalesces frames. Both the flag and the last refresh time
are small fields on `MessagesPanel`; there is no reason to add a timer or a
separate task.

Refreshing recomputes `summarize_fold` over the run (O(run length)) at most ten
times a second. That is cheap for ordinary runs. If a very long run makes it
measurable, the counts string can be cached between structural events and only
the detail span replaced; that is not needed for a first cut.

## Risks / Trade-offs

- **Width pressure at 60-80 columns** -> activity-first fallback; counts return
  when the run settles.
- **Thought snippets are raw markdown** -> latest non-empty line, dim style, and
  one-line truncation; the reader still sees role and content.
- **Per-refresh O(run) summary work** -> capped at the throttle rate; cache the
  counts later if profiling shows it.
- **Throttle tests can become timing-dependent** -> drive the last-refresh time
  directly in tests, as `file_picker` does with its debounce, instead of sleeping.
- **Theme contrast** -> `tool_dim` is already used for notices and annotations;
  theme authors can tune it.
- **Stacked change** -> `compact-transcript` must archive before this change can
  sync its MODIFIED requirement; the validation info calls this out.
- **Bash raw input missing** -> fall back to the header; older restored rows and
  unusual plugins keep working.
- **Parallel count scope** -> only tools folded into the same run; visible task
  rows and other runs are intentionally excluded.

## Migration Plan

No data migration. The feature ships with compact mode and has no config key.
Rolling back is reverting the display code; session files and provider requests
are unchanged.

Archive order: `compact-transcript` first, then `compact-live-activity`. The
latter's MODIFIED requirement needs the `transcript` spec that the former
creates.

## Open Questions

None.
