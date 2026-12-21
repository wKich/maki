use maki_agent::diff::{DiffHunk, DiffLine, compute_hunks};
use maki_agent::{SnapshotLine, SnapshotSpan, SpanStyle};

pub(crate) const DIFF_MAX_INPUT_BYTES: usize = 64 * 1024;
pub(crate) const DIFF_DEFAULT_MAX_LINES: usize = 200;
pub(crate) const DIFF_HARD_MAX_LINES: usize = 1000;
const GAP_TEXT: &str = "...";
const GAP_PADDING: &str = "  ";
const GUTTER_PADDING: &str = "  ";
const SIGN_ADDED: &str = "+ ";
const SIGN_REMOVED: &str = "- ";
const STYLE_DIM: &str = "tool_dim";
const STYLE_OLD: &str = "diff_old";
const STYLE_NEW: &str = "diff_new";
const STYLE_OLD_EMPHASIS: &str = "diff_old_emphasis";
const STYLE_NEW_EMPHASIS: &str = "diff_new_emphasis";
const STYLE_OLD_SIGN: &str = "diff_old_sign";
const STYLE_NEW_SIGN: &str = "diff_new_sign";
const STYLE_LINE_NR: &str = "diff_line_nr";
const STYLE_OLD_LINE_NR: &str = "diff_old_line_nr";
const STYLE_NEW_LINE_NR: &str = "diff_new_line_nr";
const OMISSION_PREFIX: &str = "  … ";
const OMISSION_SUFFIX: &str = " more lines";

fn named(text: impl Into<String>, style: &str) -> SnapshotSpan {
    SnapshotSpan {
        text: text.into(),
        style: SpanStyle::Named(style.into()),
    }
}

fn default_span(text: impl Into<String>) -> SnapshotSpan {
    SnapshotSpan {
        text: text.into(),
        style: SpanStyle::Default,
    }
}

fn nr_width(hunks: &[DiffHunk]) -> usize {
    let mut max_nr = 1usize;
    for hunk in hunks {
        let mut nr = hunk.before_start;
        for line in &hunk.lines {
            if !matches!(line, DiffLine::Added(_)) {
                max_nr = max_nr.max(nr);
                nr += 1;
            }
        }
    }
    max_nr.max(1).ilog10() as usize + 1
}

fn change_line(
    sign: &str,
    spans: &[maki_agent::diff::DiffSpan],
    sign_style: &str,
    base_style: &str,
    emphasis_style: &str,
) -> Vec<SnapshotSpan> {
    let mut out = vec![named(sign, sign_style)];
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        out.push(named(
            span.text.clone(),
            if span.emphasized {
                emphasis_style
            } else {
                base_style
            },
        ));
    }
    out
}

pub(crate) fn render_hunks_lines(
    hunks: &[DiffHunk],
    line_numbers: bool,
    max_lines: usize,
) -> (Vec<SnapshotLine>, usize) {
    let max_lines = max_lines.max(1);
    let width = nr_width(hunks);
    let mut lines = Vec::new();
    for (index, hunk) in hunks.iter().enumerate() {
        if index > 0 {
            lines.push(SnapshotLine {
                spans: vec![named(GAP_TEXT, STYLE_DIM), default_span(GAP_PADDING)],
            });
        }
        let mut nr = hunk.before_start;
        for line in &hunk.lines {
            let spans = match line {
                DiffLine::Unchanged(text) => {
                    let mut spans = Vec::new();
                    if line_numbers {
                        spans.push(named(format!("{nr:>width$} "), STYLE_LINE_NR));
                        spans.push(default_span(GUTTER_PADDING));
                    }
                    spans.push(default_span(text.clone()));
                    nr += 1;
                    spans
                }
                DiffLine::Removed(diff_spans) => {
                    let mut spans = Vec::new();
                    if line_numbers {
                        spans.push(named(format!("{nr:>width$} "), STYLE_OLD_LINE_NR));
                        nr += 1;
                    }
                    spans.extend(change_line(
                        SIGN_REMOVED,
                        diff_spans,
                        STYLE_OLD_SIGN,
                        STYLE_OLD,
                        STYLE_OLD_EMPHASIS,
                    ));
                    spans
                }
                DiffLine::Added(diff_spans) => {
                    let mut spans = Vec::new();
                    if line_numbers {
                        spans.push(named(" ".repeat(width + 1), STYLE_NEW_LINE_NR));
                    }
                    spans.extend(change_line(
                        SIGN_ADDED,
                        diff_spans,
                        STYLE_NEW_SIGN,
                        STYLE_NEW,
                        STYLE_NEW_EMPHASIS,
                    ));
                    spans
                }
            };
            lines.push(SnapshotLine { spans });
        }
    }
    let total = lines.len();
    if total <= max_lines {
        return (lines, total);
    }
    lines.truncate(max_lines - 1);
    let hidden = total - lines.len();
    lines.push(SnapshotLine {
        spans: vec![named(
            format!("{OMISSION_PREFIX}{hidden}{OMISSION_SUFFIX}"),
            STYLE_DIM,
        )],
    });
    (lines, total)
}

pub(crate) fn render_diff_lines(
    before: &str,
    after: &str,
    line_numbers: bool,
    max_lines: usize,
) -> (Vec<SnapshotLine>, usize) {
    render_hunks_lines(&compute_hunks(before, after), line_numbers, max_lines)
}
