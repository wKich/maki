# Tasks

## 1. Activity selection and labels

- [x] 1.1 Replace `FoldSummary.first_busy` with `last_busy` and select the newest running tool; verify fold tests cover latest-tool selection and the nothing-finished fallback
- [x] 1.2 Add a `StreamingContent` accessor for the latest non-empty stream line; verify tests cover an empty stream, blank tail lines, and multi-line reasoning
- [x] 1.3 Add the summary tool label `{tool} (+N)> {header}`, count only other running tools in the same run, and use the first line of a bash raw command with the header as fallback; verify table tests for parallel counts, zero, bash command, and missing raw input
- [x] 1.4 Sanitize labels to one line and preserve the `(+N)>` prefix when truncating; verify tests for multi-line commands, tabs, and prefix preservation

## 2. Summary rendering

- [x] 2.1 Add the live detail to `summary_line` after counts, or alone when nothing has finished or the counts cannot share the row; verify rendered tests for counts+detail, detail-only, and one-row height
- [x] 2.2 Use `tool_dim` for counts and detail while keeping the spinner and success/error marker colors; verify buffer style tests for running, settled, and failed summaries
- [x] 2.3 Show the streaming thought detail when it belongs to the run and otherwise the latest running tool; verify panel tests for thought precedence, latest tool, and standalone live thoughts
- [x] 2.4 Show no live detail on an expanded run; verify expanding a busy run keeps `−`, counts, and the running rows visible
- [x] 2.5 Hoist the one-line fit/ellipsis helper from `plan_form` and reuse it for the summary; verify narrow-width tests truncate the detail without wrapping
- [x] 2.6 Wire `rebuild_fold_summary` and `push_live_thought_summary` to build the detail from the current stream and fold state; verify a summary that grows while live updates its counts, detail, and parallel count

## 3. Throttled live updates

- [x] 3.1 Add the ~100ms refresh constant and dirty/last-refresh state; mark the detail dirty from `thinking_delta` and refresh immediately on the first delta and when the interval has elapsed; verify with controlled timestamps rather than sleeps
- [x] 3.2 Flush a pending detail from `tick` with `Dirty::YES`, and keep tool start, finish, background outcome, flush, reset, expand, and resize immediate; verify each path updates without the throttle delay
- [x] 3.3 Verify streaming tokens cannot rebuild the summary more than once per interval and that the trailing change still lands; use the controlled timestamp and a segment-text assertion

## 4. Verification

- [x] 4.1 Run `just check`, `just lint`, and the affected `maki-ui` tests; fix failures before handoff
- [x] 4.2 Run `just test` and confirm the workspace suite passes with no new flaky tests
- [x] 4.3 Confirm compact mode is still display-only, no config or docs keys changed, and `openspec validate compact-live-activity` reports the expected stacked-spec note

## Workflow follow-up

- Implement from these tasks with the OpenSpec apply workflow; explore mode does not implement.
- Archive `compact-transcript` first, because its delta creates the `transcript` spec that this change modifies.
- Archive this change after review and verification.
- Verify the archived specs and tasks state.
