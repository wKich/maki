use std::fmt::Write;
use std::ops::Range;

use maki_agent::ToolOutput;
use maki_agent::tools::{
    BASH_TOOL_NAME, EDIT_TOOL_NAME, MULTIEDIT_TOOL_NAME, QUESTION_TOOL_NAME, READ_TOOL_NAME,
    TASK_TOOL_NAME, WRITE_TOOL_NAME,
};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::animation::spinner_str;
use crate::components::tool_display::{
    THINKING_LABEL, TOOL_INDICATOR, append_right_info, usage_columns,
};
use crate::components::{BackgroundOutcome, DisplayMessage, DisplayRole, ToolStatus, fit};
use crate::theme;

const EDIT_LINES_TOOL_NAME: &str = "edit_lines";
const INSERT_LINES_TOOL_NAME: &str = "insert_lines";
const BASH_COMMAND_KEY: &str = "command";
const FOLD_EXPANDED_MARK: &str = "− ";
const FOLD_SEPARATOR: &str = ", ";
const DETAIL_SEPARATOR: &str = " · ";
/// Columns of detail text a row that also carries counts has to keep, or the
/// counts make way for the activity.
const MIN_DETAIL_COLS: usize = 10;

pub(super) struct Fold {
    pub first_msg: usize,
    pub end_msg: usize,
    pub summary_seg: usize,
    pub spacer_seg: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FoldSummary {
    pub commands: usize,
    pub edits: usize,
    pub thoughts: usize,
    pub reads: usize,
    pub tools: usize,
    pub instructions: usize,
    pub finished: usize,
    pub running: usize,
    pub failed: bool,
    /// The newest running tool, which is the one the summary names.
    pub last_busy: Option<usize>,
    pub usage: Option<usize>,
    /// A reasoning stream that has not become a message yet.
    pub live_thought: bool,
}

pub(super) fn is_foldable(msg: &DisplayMessage) -> bool {
    match &msg.role {
        DisplayRole::Thinking => true,
        DisplayRole::Tool(tool) => {
            tool.name.as_ref() != QUESTION_TOOL_NAME
                && (msg.background.is_none() || tool.name.as_ref() != TASK_TOOL_NAME)
        }
        _ => false,
    }
}

/// A notice that reports how a background task ended. It closes the run it
/// follows instead of being a boundary of its own.
pub(super) fn is_task_notice(msg: &DisplayMessage) -> bool {
    matches!(&msg.role, DisplayRole::Notice) && msg.task_end.is_some()
}

/// The maximal contiguous runs of foldable messages, each with the task
/// notices that close it. Empty in full mode.
pub(super) fn fold_plan(messages: &[DisplayMessage], compact: bool) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    if !compact {
        return runs;
    }
    let mut start = None;
    let mut closed = false;
    for (i, msg) in messages.iter().enumerate() {
        if is_foldable(msg) {
            if closed && let Some(from) = start.take() {
                runs.push(from..i);
            }
            start.get_or_insert(i);
            closed = false;
        } else if is_task_notice(msg) {
            closed = start.is_some();
        } else if let Some(from) = start.take() {
            runs.push(from..i);
            closed = false;
        }
    }
    if let Some(from) = start {
        runs.push(from..messages.len());
    }
    runs
}

pub(super) fn summarize_fold(messages: &[DisplayMessage]) -> FoldSummary {
    let mut summary = FoldSummary::default();
    let mut instruction_paths: Vec<&str> = Vec::new();
    for (i, msg) in messages.iter().enumerate() {
        match &msg.role {
            DisplayRole::Thinking => summary.thoughts += 1,
            DisplayRole::Tool(tool) => {
                if let Some(blocks) = msg
                    .tool_output
                    .as_deref()
                    .and_then(ToolOutput::instructions)
                {
                    for block in blocks {
                        if !instruction_paths.contains(&block.path.as_str()) {
                            instruction_paths.push(block.path.as_str());
                        }
                    }
                }
                let running = msg
                    .background
                    .as_ref()
                    .map_or(tool.status == ToolStatus::InProgress, |badge| {
                        badge.outcome.is_none()
                    });
                if running {
                    summary.running += 1;
                    summary.last_busy = Some(i);
                } else {
                    summary.finished += 1;
                    summary.failed |= msg
                        .background
                        .as_ref()
                        .map_or(tool.status == ToolStatus::Error, |badge| {
                            badge.outcome == Some(BackgroundOutcome::Error)
                        });
                    count_tool(&mut summary, &tool.name);
                }
            }
            _ => {}
        }
        if msg.turn_usage.is_some() {
            summary.usage = Some(i);
        }
    }
    summary.instructions = instruction_paths.len();
    summary.finished += summary.thoughts;
    summary
}

fn count_tool(summary: &mut FoldSummary, name: &str) {
    match name {
        BASH_TOOL_NAME => summary.commands += 1,
        WRITE_TOOL_NAME
        | EDIT_TOOL_NAME
        | MULTIEDIT_TOOL_NAME
        | EDIT_LINES_TOOL_NAME
        | INSERT_LINES_TOOL_NAME => summary.edits += 1,
        READ_TOOL_NAME => summary.reads += 1,
        _ => summary.tools += 1,
    }
}

/// One line naming what the run is doing now: the streaming thought, else the
/// latest running tool.
struct LiveDetail {
    prefix: String,
    /// The same tool without its `(+N)` count, for rows that cannot hold it.
    bare_prefix: Option<String>,
    text: String,
}

impl LiveDetail {
    /// Spans for a row `budget` columns wide. Keeps the `(+N)` suffix while it
    /// leaves room for readable text, and gives the detail up when even the
    /// bare prefix does not.
    fn spans(&self, budget: usize, style: Style) -> Option<Vec<Span<'static>>> {
        let prefix = if self.prefix.width() + MIN_DETAIL_COLS <= budget {
            &self.prefix
        } else {
            self.bare_prefix
                .as_ref()
                .filter(|bare| bare.width() + MIN_DETAIL_COLS <= budget)?
        };
        Some(vec![
            Span::styled(prefix.clone(), style),
            Span::styled(self.text.clone(), style),
        ])
    }
}

fn live_detail(
    summary: &FoldSummary,
    messages: &[DisplayMessage],
    thought: Option<&str>,
) -> Option<LiveDetail> {
    if let Some(line) = thought {
        return Some(LiveDetail {
            prefix: THINKING_LABEL.to_owned(),
            bare_prefix: None,
            text: one_line(line),
        });
    }
    let msg = messages.get(summary.last_busy?)?;
    let tool = msg.role.tool_name()?;
    let others = summary.running.saturating_sub(1);
    Some(LiveDetail {
        prefix: if others == 0 {
            format!("{tool}> ")
        } else {
            format!("{tool} (+{others})> ")
        },
        bare_prefix: (others > 0).then(|| format!("{tool}> ")),
        text: one_line(tool_header(msg, tool)),
    })
}

/// The text after a tool's `>`: bash's command when its input carries one,
/// otherwise the first line of the header.
fn tool_header<'a>(msg: &'a DisplayMessage, tool: &str) -> &'a str {
    if tool == BASH_TOOL_NAME
        && let Some(command) = msg
            .tool_raw_input
            .as_deref()
            .and_then(|input| input.get(BASH_COMMAND_KEY))
            .and_then(serde_json::Value::as_str)
    {
        return command;
    }
    msg.text
        .split_once('\n')
        .map_or(msg.text.as_str(), |(header, _)| header)
}

/// A label is one row: its first line, with control whitespace folded into
/// single spaces.
fn one_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The summary row's body, gutter marker, and whether the gutter spins.
pub(super) fn summary_line(
    summary: &FoldSummary,
    messages: &[DisplayMessage],
    expanded: bool,
    width: u16,
    thought: Option<&str>,
) -> (Vec<Line<'static>>, Span<'static>, bool) {
    let palette = theme::current();
    let (gutter, spins) = if expanded {
        (Span::styled(FOLD_EXPANDED_MARK, palette.tool_dim), false)
    } else if summary.failed {
        (Span::styled(TOOL_INDICATOR, palette.tool_error), false)
    } else if summary.running > 0 || summary.live_thought {
        (Span::styled(spinner_str(0), palette.spinner), true)
    } else {
        (Span::styled(TOOL_INDICATOR, palette.tool_success), false)
    };
    let usage = summary
        .usage
        .and_then(|i| messages.get(i))
        .and_then(|msg| msg.turn_usage.as_deref());
    let budget = usize::from(width).saturating_sub(usage_columns(usage));
    let body = summary_body(summary, messages, expanded, thought, budget);
    let mut line = fit(body, budget);
    append_right_info(&mut line, None, usage, None, width);
    (vec![line], gutter, spins)
}

fn summary_body(
    summary: &FoldSummary,
    messages: &[DisplayMessage],
    expanded: bool,
    thought: Option<&str>,
    budget: usize,
) -> Vec<Span<'static>> {
    let style = theme::current().tool_dim;
    let counts = category_text(summary);
    let detail = if expanded {
        None
    } else {
        live_detail(summary, messages, thought)
    };
    let Some(detail) = detail else {
        return vec![Span::styled(counts, style)];
    };
    let shared = if counts.is_empty() {
        None
    } else {
        budget
            .checked_sub(counts.width() + DETAIL_SEPARATOR.width())
            .and_then(|rest| detail.spans(rest, style))
    };
    let Some(shared) = shared else {
        return detail.spans(budget, style).unwrap_or_default();
    };
    let mut body = vec![
        Span::styled(counts, style),
        Span::styled(DETAIL_SEPARATOR, style),
    ];
    body.extend(shared);
    body
}

fn category_text(summary: &FoldSummary) -> String {
    let mut out = String::new();
    push_count(&mut out, summary.commands, "command", "commands");
    push_count(&mut out, summary.edits, "edit", "edits");
    push_count(&mut out, summary.thoughts, "thought", "thoughts");
    push_count(&mut out, summary.reads, "read", "reads");
    push_count(&mut out, summary.tools, "tool", "tools");
    push_count(
        &mut out,
        summary.instructions,
        "instruction",
        "instructions",
    );
    out
}

fn push_count(out: &mut String, count: usize, one: &str, many: &str) {
    if count == 0 {
        return;
    }
    if !out.is_empty() {
        out.push_str(FOLD_SEPARATOR);
    }
    let _ = write!(out, "{count} {}", if count == 1 { one } else { many });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{BackgroundBadge, ToolRole};
    use maki_agent::{InstructionBlock, TextOutput};
    use std::sync::Arc;
    use test_case::test_case;

    const HEADER: &str = "run";
    const USAGE: &str = "10 tokens";
    const COMMAND: &str = "cargo nextest run -p maki-ui";
    const LIVE_THOUGHT: &str = "weighing the options";
    const NARROW: u16 = 40;

    use crate::components::ELLIPSIS;

    #[derive(Clone, Copy)]
    enum Kind {
        Thinking,
        Tool,
        Bash,
        Question,
        Background,
        BackgroundTask,
        Assistant,
        User,
        Notice,
        TaskNotice,
    }

    fn message(kind: Kind) -> DisplayMessage {
        let role = |name: &str, status| {
            DisplayRole::Tool(Box::new(ToolRole {
                id: name.into(),
                status,
                name: Arc::from(name),
            }))
        };
        let mut msg = match kind {
            Kind::Thinking => DisplayMessage::new(DisplayRole::Thinking, String::from("thought")),
            Kind::Tool => {
                DisplayMessage::new(role(READ_TOOL_NAME, ToolStatus::Success), String::new())
            }
            Kind::Bash => {
                DisplayMessage::new(role(BASH_TOOL_NAME, ToolStatus::Success), String::new())
            }
            Kind::Question => {
                DisplayMessage::new(role(QUESTION_TOOL_NAME, ToolStatus::Success), String::new())
            }
            Kind::Background => {
                let mut msg =
                    DisplayMessage::new(role(BASH_TOOL_NAME, ToolStatus::Success), String::new());
                msg.background = Some(BackgroundBadge {
                    id: "task".into(),
                    started_at: None,
                    outcome: None,
                });
                msg
            }
            Kind::BackgroundTask => {
                let mut msg =
                    DisplayMessage::new(role(TASK_TOOL_NAME, ToolStatus::Success), String::new());
                msg.background = Some(BackgroundBadge {
                    id: "task".into(),
                    started_at: None,
                    outcome: None,
                });
                msg
            }
            Kind::Assistant => DisplayMessage::new(DisplayRole::Assistant, String::from("answer")),
            Kind::User => DisplayMessage::new(DisplayRole::User, String::from("prompt")),
            Kind::Notice => DisplayMessage::new(DisplayRole::Notice, String::from("notice")),
            Kind::TaskNotice => {
                let mut msg = DisplayMessage::new(DisplayRole::Notice, String::from("notice"));
                msg.task_end = Some(BackgroundOutcome::Done);
                msg
            }
        };
        if matches!(
            kind,
            Kind::Tool | Kind::Bash | Kind::Question | Kind::Background | Kind::BackgroundTask
        ) {
            msg.text = String::from(HEADER);
        }
        msg
    }

    fn tool(name: &str, status: ToolStatus) -> DisplayMessage {
        DisplayMessage::new(
            DisplayRole::Tool(Box::new(ToolRole {
                id: name.into(),
                status,
                name: Arc::from(name),
            })),
            String::from(HEADER),
        )
    }

    fn thinking() -> DisplayMessage {
        DisplayMessage::new(DisplayRole::Thinking, String::from("thought"))
    }

    fn instruction_tool(path: &str) -> DisplayMessage {
        let mut msg = tool(READ_TOOL_NAME, ToolStatus::Success);
        msg.tool_output = Some(Arc::new(ToolOutput::Plain(TextOutput {
            text: String::from("ok"),
            instructions: Some(vec![InstructionBlock {
                path: path.into(),
                content: String::from("instructions"),
            }]),
            state: None,
            loaded_tools: Vec::new(),
        })));
        msg
    }

    fn ranges(messages: &[DisplayMessage], compact: bool) -> Vec<(usize, usize)> {
        fold_plan(messages, compact)
            .into_iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    #[test_case(&[Kind::Thinking, Kind::Tool, Kind::Bash], &[(0, 3)] ; "consecutive_activity_shares_one_run")]
    #[test_case(&[Kind::Assistant, Kind::Tool], &[(1, 2)] ; "assistant_text_bounds_a_run")]
    #[test_case(&[Kind::User, Kind::Tool], &[(1, 2)] ; "user_message_bounds_a_run")]
    #[test_case(&[Kind::Tool, Kind::Notice, Kind::Tool], &[(0, 1), (2, 3)] ; "notice_splits_the_run")]
    #[test_case(&[Kind::Tool, Kind::TaskNotice, Kind::Tool], &[(0, 2), (2, 3)] ; "a_task_notice_closes_the_run_it_follows")]
    #[test_case(&[Kind::Tool, Kind::TaskNotice, Kind::TaskNotice], &[(0, 3)] ; "consecutive_task_notices_join_the_run")]
    #[test_case(&[Kind::Tool, Kind::TaskNotice, Kind::TaskNotice, Kind::Tool], &[(0, 3), (3, 4)] ; "a_task_notice_still_splits_from_the_next_run")]
    #[test_case(&[Kind::TaskNotice, Kind::Tool], &[(1, 2)] ; "a_task_notice_without_a_run_keeps_its_row")]
    #[test_case(&[Kind::Tool, Kind::Notice, Kind::TaskNotice], &[(0, 1)] ; "a_plain_notice_leaves_the_task_notice_visible")]
    #[test_case(&[Kind::Tool, Kind::Question, Kind::Tool], &[(0, 1), (2, 3)] ; "question_stays_visible_and_splits")]
    #[test_case(&[Kind::Tool, Kind::Background, Kind::Tool], &[(0, 3)] ; "a_moved_bash_folds_into_the_run")]
    #[test_case(&[Kind::Tool, Kind::BackgroundTask, Kind::Tool], &[(0, 1), (2, 3)] ; "a_moved_task_stays_visible_and_splits")]
    #[test_case(&[Kind::Thinking], &[(0, 1)] ; "single_item_still_folds")]
    #[test_case(&[], &[] ; "no_messages")]
    fn fold_plan_groups_maximal_runs(kinds: &[Kind], expected: &[(usize, usize)]) {
        let messages: Vec<_> = kinds.iter().copied().map(message).collect();
        assert_eq!(ranges(&messages, true), expected);
    }

    #[test]
    fn fold_plan_is_empty_in_full_mode() {
        let messages = vec![tool(BASH_TOOL_NAME, ToolStatus::Success), thinking()];
        assert!(ranges(&messages, false).is_empty());
    }

    #[test]
    fn summarize_counts_finished_work_in_category_order() {
        let messages = vec![
            tool(BASH_TOOL_NAME, ToolStatus::Success),
            tool(BASH_TOOL_NAME, ToolStatus::Success),
            tool(WRITE_TOOL_NAME, ToolStatus::Success),
            thinking(),
            thinking(),
            thinking(),
            tool(READ_TOOL_NAME, ToolStatus::Success),
            tool(READ_TOOL_NAME, ToolStatus::Success),
            tool(READ_TOOL_NAME, ToolStatus::Success),
            tool(READ_TOOL_NAME, ToolStatus::Success),
            tool("glob", ToolStatus::Success),
            tool("task", ToolStatus::Success),
        ];

        let summary = summarize_fold(&messages);

        assert_eq!(summary.commands, 2);
        assert_eq!(summary.edits, 1);
        assert_eq!(summary.thoughts, 3);
        assert_eq!(summary.reads, 4);
        assert_eq!(summary.tools, 2);
        assert_eq!(
            category_text(&summary),
            "2 commands, 1 edit, 3 thoughts, 4 reads, 2 tools"
        );
    }

    #[test]
    fn summarize_uses_singular_forms() {
        let messages = vec![
            tool(BASH_TOOL_NAME, ToolStatus::Success),
            tool(READ_TOOL_NAME, ToolStatus::Success),
        ];
        assert_eq!(
            category_text(&summarize_fold(&messages)),
            "1 command, 1 read"
        );
    }

    #[test]
    fn summarize_counts_only_finished_tools() {
        let messages = vec![
            tool(READ_TOOL_NAME, ToolStatus::Success),
            tool("glob", ToolStatus::InProgress),
            tool("task", ToolStatus::InProgress),
        ];

        let summary = summarize_fold(&messages);

        assert_eq!(summary.reads, 1);
        assert_eq!(summary.tools, 0);
        assert_eq!(summary.running, 2);
        assert_eq!(summary.finished, 1);
        assert_eq!(summary.last_busy, Some(2));
    }

    #[test]
    fn summarize_counts_distinct_instruction_paths() {
        let messages = vec![
            instruction_tool("AGENTS.md"),
            instruction_tool("AGENTS.md"),
            instruction_tool("CLAUDE.md"),
        ];
        assert_eq!(summarize_fold(&messages).instructions, 2);
        assert!(category_text(&summarize_fold(&messages)).ends_with("2 instructions"));
    }

    fn moved(name: &str, outcome: Option<BackgroundOutcome>) -> DisplayMessage {
        let mut msg = tool(name, ToolStatus::Success);
        msg.background = Some(BackgroundBadge {
            id: "task".into(),
            started_at: None,
            outcome,
        });
        msg
    }

    #[test_case(None, 1, 0 ; "running_until_the_outcome_lands")]
    #[test_case(Some(BackgroundOutcome::Done), 0, 1 ; "done_counts_the_call")]
    fn summarize_reads_a_moved_call_from_its_badge(
        outcome: Option<BackgroundOutcome>,
        running: usize,
        commands: usize,
    ) {
        let messages = vec![
            tool(READ_TOOL_NAME, ToolStatus::Success),
            moved(BASH_TOOL_NAME, outcome),
        ];
        let summary = summarize_fold(&messages);

        assert_eq!(summary.running, running);
        assert_eq!(summary.commands, commands);
        assert_eq!(summary.finished, 1 + commands);
        assert!(!summary.failed);
    }

    #[test]
    fn summarize_marks_a_failed_moved_call() {
        let summary = summarize_fold(&[moved(BASH_TOOL_NAME, Some(BackgroundOutcome::Error))]);

        assert!(summary.failed);
        assert_eq!(summary.commands, 1);
        assert_eq!(summary.running, 0);
    }

    fn line_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    fn summary_of(messages: &[DisplayMessage], thought: Option<&str>) -> String {
        let (lines, ..) = summary_line(&summarize_fold(messages), messages, false, 80, thought);
        line_text(&lines[0])
    }

    fn with_command(mut msg: DisplayMessage, command: &str) -> DisplayMessage {
        msg.tool_raw_input = Some(Arc::new(serde_json::json!({ "command": command })));
        msg
    }

    fn running(name: &str) -> DisplayMessage {
        tool(name, ToolStatus::InProgress)
    }

    #[test]
    fn summary_marks_success_with_a_green_dot() {
        let messages = vec![
            tool(BASH_TOOL_NAME, ToolStatus::Success),
            tool(READ_TOOL_NAME, ToolStatus::Success),
        ];
        let (lines, gutter, spins) =
            summary_line(&summarize_fold(&messages), &messages, false, 80, None);

        assert_eq!(gutter.content, TOOL_INDICATOR);
        assert_eq!(gutter.style, theme::current().tool_success);
        assert!(!spins);
        assert!(line_text(&lines[0]).contains("1 command, 1 read"));
    }

    #[test]
    fn summary_is_expanded_minus_with_counts() {
        let messages = vec![tool(BASH_TOOL_NAME, ToolStatus::Success)];
        let (lines, gutter, spins) =
            summary_line(&summarize_fold(&messages), &messages, true, 80, None);

        assert_eq!(gutter.content, FOLD_EXPANDED_MARK);
        assert!(!spins);
        assert!(line_text(&lines[0]).contains("1 command"));
    }

    #[test]
    fn summary_names_the_latest_running_tool_before_any_finish() {
        let messages = vec![running(BASH_TOOL_NAME), running("glob")];
        let (lines, _, spins) =
            summary_line(&summarize_fold(&messages), &messages, false, 80, None);

        assert!(spins);
        assert_eq!(line_text(&lines[0]), format!("glob (+1)> {HEADER}"));
    }

    #[test]
    fn summary_shows_spinner_counts_and_the_running_tool() {
        let messages = vec![tool(READ_TOOL_NAME, ToolStatus::Success), running("glob")];
        let (lines, _, spins) =
            summary_line(&summarize_fold(&messages), &messages, false, 80, None);
        let text = line_text(&lines[0]);

        assert!(spins);
        assert_eq!(text, format!("1 read{DETAIL_SEPARATOR}glob> {HEADER}"));
    }

    #[test]
    fn summary_shows_a_thought_over_a_running_tool() {
        let messages = vec![
            tool(READ_TOOL_NAME, ToolStatus::Success),
            running(BASH_TOOL_NAME),
        ];
        let text = summary_of(&messages, Some(LIVE_THOUGHT));

        assert_eq!(
            text,
            format!("1 read{DETAIL_SEPARATOR}thinking> {LIVE_THOUGHT}")
        );
    }

    #[test]
    fn summary_shows_a_thought_without_counts() {
        let messages = vec![running(BASH_TOOL_NAME)];
        let text = summary_of(&messages, Some(LIVE_THOUGHT));

        assert_eq!(text, format!("thinking> {LIVE_THOUGHT}"));
    }

    #[test]
    fn summary_counts_other_parallel_running_tools() {
        let messages = vec![
            running(READ_TOOL_NAME),
            running(BASH_TOOL_NAME),
            with_command(running(BASH_TOOL_NAME), COMMAND),
        ];
        let text = summary_of(&messages, None);

        assert_eq!(text, format!("{BASH_TOOL_NAME} (+2)> {COMMAND}"));
    }

    #[test]
    fn summary_omits_the_parallel_count_for_a_sole_tool() {
        let text = summary_of(&[running("glob")], None);

        assert_eq!(text, format!("glob> {HEADER}"));
    }

    #[test]
    fn summary_shows_bash_the_raw_command() {
        let messages = vec![with_command(running(BASH_TOOL_NAME), COMMAND)];
        let text = summary_of(&messages, None);

        assert_eq!(text, format!("{BASH_TOOL_NAME}> {COMMAND}"));
    }

    #[test]
    fn summary_falls_back_to_the_header_without_a_raw_command() {
        let messages = vec![running(BASH_TOOL_NAME)];
        let text = summary_of(&messages, None);

        assert_eq!(text, format!("{BASH_TOOL_NAME}> {HEADER}"));
    }

    #[test]
    fn summary_keeps_a_bash_command_on_one_line() {
        let command = "cargo\tbuild &&\n  cargo test";
        let messages = vec![with_command(running(BASH_TOOL_NAME), command)];
        let text = summary_of(&messages, None);

        assert_eq!(text, format!("{BASH_TOOL_NAME}> cargo build &&"));
    }

    #[test]
    fn summary_keeps_the_parallel_prefix_when_it_truncates() {
        let messages = vec![
            tool(READ_TOOL_NAME, ToolStatus::Success),
            running(READ_TOOL_NAME),
            running(BASH_TOOL_NAME),
            with_command(running(BASH_TOOL_NAME), &COMMAND.repeat(3)),
        ];
        let (lines, ..) = summary_line(&summarize_fold(&messages), &messages, false, NARROW, None);
        let text = line_text(&lines[0]);

        assert_eq!(lines.len(), 1);
        assert!(UnicodeWidthStr::width(text.as_str()) <= usize::from(NARROW));
        assert!(
            text.starts_with(&format!("1 read{DETAIL_SEPARATOR}{BASH_TOOL_NAME} (+2)> ")),
            "{text}"
        );
        assert!(text.ends_with(ELLIPSIS), "{text}");
    }

    #[test]
    fn summary_drops_the_counts_for_the_activity_on_a_narrow_row() {
        let messages = vec![
            tool(READ_TOOL_NAME, ToolStatus::Success),
            running(BASH_TOOL_NAME),
        ];
        let (lines, ..) = summary_line(&summarize_fold(&messages), &messages, false, 20, None);

        assert_eq!(line_text(&lines[0]), format!("{BASH_TOOL_NAME}> {HEADER}"));
    }

    #[test]
    fn summary_shows_no_detail_on_an_expanded_run() {
        let messages = vec![
            tool(READ_TOOL_NAME, ToolStatus::Success),
            running(BASH_TOOL_NAME),
        ];
        let (lines, gutter, spins) = summary_line(
            &summarize_fold(&messages),
            &messages,
            true,
            80,
            Some(LIVE_THOUGHT),
        );

        assert_eq!(gutter.content, FOLD_EXPANDED_MARK);
        assert!(!spins);
        assert_eq!(line_text(&lines[0]), "1 read");
    }

    #[test]
    fn summary_marks_a_failure() {
        let messages = vec![
            tool(BASH_TOOL_NAME, ToolStatus::Error),
            tool(READ_TOOL_NAME, ToolStatus::Success),
        ];
        let (lines, gutter, spins) =
            summary_line(&summarize_fold(&messages), &messages, false, 80, None);

        assert_eq!(gutter.content, TOOL_INDICATOR);
        assert_eq!(gutter.style, theme::current().tool_error);
        assert!(!spins);
        assert!(line_text(&lines[0]).contains("1 command, 1 read"));
    }

    #[test]
    fn summary_right_aligns_the_turn_usage() {
        let mut messages = vec![tool(READ_TOOL_NAME, ToolStatus::Success)];
        messages[0].turn_usage = Some(USAGE.into());

        let (lines, ..) = summary_line(&summarize_fold(&messages), &messages, false, 80, None);
        let text = line_text(&lines[0]);

        assert!(text.starts_with("1 read"));
        assert!(text.ends_with(USAGE));
        assert!(text[..text.len() - USAGE.len()].ends_with(' '));
    }
}
