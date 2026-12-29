use std::collections::HashSet;

use maki_agent::diff::{DiffLine, compute_hunks};
use maki_agent::permission_prompt::{fallback_description, tool_description};
use maki_agent::permissions::is_broad_rule;
use maki_agent::types::{
    BashAnalysis, DefaultColor, InlineStyle, PromptDiffBlock, PromptDisplay, PromptEffectFacts,
    PromptOperator, PromptRange, PromptTextRange, SnapshotLine, SnapshotSpan, SpanColor, SpanStyle,
};
use maki_agent::{PermissionPromptModel, PromptToolFacts};
use maki_config::ToolKey;
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

pub(crate) const HIGHLIGHT_MAX_BYTES: usize = 64 * 1024;
pub(crate) const HIGHLIGHT_MAX_LINES: usize = 512;
const COMMAND_COLLAPSED_MAX_LINES: usize = 20;
const COMMAND_COLLAPSED_MAX_BYTES: usize = 4096;
const COMMAND_EXPANDED_MAX_LINES: usize = 200;
const COMMAND_EXPANDED_MAX_BYTES: usize = 8192;
const PREVIEW_COLLAPSED_MAX_LINES: usize = 20;
const PREVIEW_COLLAPSED_MAX_BYTES: usize = 4096;
const PREVIEW_EXPANDED_MAX_LINES: usize = 200;
const PREVIEW_EXPANDED_MAX_BYTES: usize = 16384;
const JSON_MAX_BYTES: usize = 4096;
const MCP_NESTED_MAX_BYTES: usize = 512;
const WRAP_INDENT: usize = 4;
const DEFAULT_FETCH_METHOD: &str = "GET";
const DEFAULT_FETCH_FORMAT: &str = "markdown";
const LABEL_SCOPE: &str = "  scope ";
const LABEL_SCOPE_CONT: &str = "      + ";
const LABEL_RULE: &str = "  rule  ";
const LABEL_DESC: &str = "  desc  ";
const LABEL_COMMAND: &str = "  cmd   ";
const LABEL_EFFECTIVE: &str = "  eff   ";
const LABEL_WORKDIR: &str = "  cwd   ";
const LABEL_TIMEOUT: &str = "  time  ";
const LABEL_BACKGROUND: &str = "  bg    ";
const LABEL_METADATA: &str = "  meta  ";
const LABEL_HINT: &str = "  hint  ";
const LABEL_CAUSE: &str = "  cause ";
const LABEL_WARNING: &str = "  warn  ";
const LABEL_SNIPPET: &str = "  snippet input";
const LABEL_FOLD_EXPANDS: &str = " expands";
const LABEL_BROAD: &str = " [broad]";
const LABEL_TRUNCATED: &str = " truncated";
const LABEL_DISPLAY_ONLY: &str = " (display-only)";
const LABEL_REWRITTEN: &str = " rewritten";
const LABEL_APPEND: &str = "append";
const LABEL_REPLACE: &str = "replace";
const ELLIPSIS: &str = "  …";
const TRUNCATION_MARKER: &str = "…";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Description,
    Command,
    Metadata,
    Preview,
    Scopes,
    Rules,
    Hints,
    Cause,
    Warning,
}

impl BlockKind {
    fn is_governance(self) -> bool {
        matches!(
            self,
            Self::Scopes | Self::Rules | Self::Hints | Self::Cause | Self::Warning
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BodyBlock {
    pub kind: BlockKind,
    pub governance: bool,
    pub lines: Vec<SnapshotLine>,
    pub truncated: bool,
    pub total_lines: usize,
    pub total_bytes: usize,
    pub folded: bool,
}

impl BodyBlock {
    fn new(kind: BlockKind, lines: Vec<SnapshotLine>) -> Self {
        let (total_lines, total_bytes, truncated) = line_totals(&lines);
        Self {
            kind,
            governance: kind.is_governance(),
            lines,
            truncated,
            total_lines,
            total_bytes,
            folded: false,
        }
    }

    fn payload(
        kind: BlockKind,
        lines: Vec<SnapshotLine>,
        total_lines: usize,
        total_bytes: usize,
        truncated: bool,
        folded: bool,
    ) -> Self {
        Self {
            kind,
            governance: false,
            lines,
            truncated,
            total_lines,
            total_bytes,
            folded,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BodyOutput {
    #[allow(dead_code)]
    pub blocks: Vec<BodyBlock>,
    pub lines: Vec<SnapshotLine>,
    pub highlighted: bool,
}

pub(crate) fn build_body(
    model: &PermissionPromptModel,
    expanded: bool,
    width: u16,
    theme_generation: u64,
) -> BodyOutput {
    if let Some(precomputed) = precomputed_body(model, theme_generation) {
        return precomputed;
    }
    let details = &model.details;
    let command_text = authorized_command(model);
    let bounded_command_lines = command_text.as_deref().map(count_lines).unwrap_or(0);
    let non_command_estimate = unique_scopes(&details.scope_rules, &model.scopes).len()
        + unique_rule_lines(&details.scope_rules, &details.allow_scopes, &model.scopes).len()
        + details.causes.len()
        + details.warnings.len();
    let can_highlight = estimate_highlight_budget(
        model,
        non_command_estimate + bounded_command_lines + 16,
        command_text.as_deref().map_or(0, str::len),
    );
    let mut builder = Builder {
        model,
        details,
        expanded,
        width: width.max(1),
        can_highlight,
    };
    builder.build()
}

fn precomputed_body(model: &PermissionPromptModel, theme_generation: u64) -> Option<BodyOutput> {
    let highlight = model.details.highlight.as_ref()?;
    if highlight.lines.is_empty() {
        return None;
    }
    if highlight.theme_generation != 0 && highlight.theme_generation != theme_generation {
        return None;
    }
    let block = BodyBlock::new(BlockKind::Command, highlight.lines.clone());
    Some(BodyOutput {
        blocks: vec![block],
        lines: highlight.lines.clone(),
        highlighted: true,
    })
}

fn estimate_highlight_budget(
    model: &PermissionPromptModel,
    lines: usize,
    command_bytes: usize,
) -> bool {
    if lines > HIGHLIGHT_MAX_LINES {
        return false;
    }
    let mut bytes = command_bytes;
    for line in &model.scopes {
        bytes += line.len();
    }
    for rule in &model.details.allow_scopes {
        bytes += rule.len();
    }
    for diff in &model.details.facts.diffs {
        bytes += diff.old.len() + diff.new.len();
    }
    if let Some(preview) = &model.details.preview {
        for line in &preview.lines {
            bytes += line.spans.iter().map(|span| span.text.len()).sum::<usize>();
        }
    }
    bytes <= HIGHLIGHT_MAX_BYTES
}

struct Builder<'a> {
    model: &'a PermissionPromptModel,
    details: &'a maki_agent::PermissionPromptDetails,
    expanded: bool,
    width: u16,
    can_highlight: bool,
}

impl Builder<'_> {
    fn build(&mut self) -> BodyOutput {
        let mut blocks = Vec::new();
        self.push_cause_blocks(&mut blocks);
        self.push_warning_blocks(&mut blocks);
        self.push_description_block(&mut blocks);
        self.push_command_blocks(&mut blocks);
        self.push_preview_blocks(&mut blocks);
        self.push_scope_blocks(&mut blocks);
        self.push_hint_blocks(&mut blocks);
        let mut lines = Vec::new();
        for block in &blocks {
            lines.extend(block.lines.iter().cloned());
        }
        let highlighted = self.can_highlight
            && command_text(self.model).is_some()
            && blocks
                .iter()
                .filter(|block| block.kind == BlockKind::Command)
                .flat_map(|block| &block.lines)
                .flat_map(|line| &line.spans)
                .any(|span| matches!(span.style, SpanStyle::Inline(_)));
        BodyOutput {
            blocks,
            lines,
            highlighted,
        }
    }

    fn push_cause_blocks(&self, blocks: &mut Vec<BodyBlock>) {
        let cause_lines = cause_lines(self.details);
        if !cause_lines.is_empty() {
            blocks.push(BodyBlock::new(BlockKind::Cause, cause_lines));
        }
    }

    fn push_warning_blocks(&self, blocks: &mut Vec<BodyBlock>) {
        if self.details.warnings.is_empty() {
            return;
        }
        let lines = self
            .details
            .warnings
            .iter()
            .map(|warning| label_line(LABEL_WARNING, vec![value_span(warning.clone())]))
            .collect();
        blocks.push(BodyBlock::new(BlockKind::Warning, lines));
    }

    fn push_description_block(&self, blocks: &mut Vec<BodyBlock>) {
        let description = tool_description(
            &self.model.tool,
            &self.model.input,
            &self.details.facts,
            self.details.bash.as_ref(),
        )
        .or_else(|| fallback_description(&self.model.tool, &self.model.input, &self.details.facts));
        let Some(description) = description else {
            return;
        };
        blocks.push(BodyBlock::new(
            BlockKind::Description,
            vec![label_line(LABEL_DESC, vec![value_span(description)])],
        ));
    }

    fn push_command_blocks(&mut self, blocks: &mut Vec<BodyBlock>) {
        if is_bash(&self.model.tool) {
            self.push_bash_command_blocks(blocks);
        } else {
            self.push_display_metadata_blocks(blocks);
        }
    }

    fn push_bash_command_blocks(&mut self, blocks: &mut Vec<BodyBlock>) {
        let display = self.details.display.as_ref();
        let authorized = authorized_command(self.model);
        let leading_cd = self
            .details
            .bash
            .as_ref()
            .and_then(|bash| bash.leading_cd.as_ref());
        let explicit_workdir =
            display
                .and_then(|d| d.workdir.as_deref())
                .or(self.details.facts.workdir.as_deref());
        let effective = display.and_then(|d| d.effective_command.as_deref());
        let rewritten = display.is_some_and(|d| d.rewritten);
        let shown_authorized = if effective.is_none() {
            explicit_workdir
                .or_else(|| leading_cd.map(|split| split.workdir.as_str()))
                .and_then(|_| {
                    leading_cd
                        .filter(|_| explicit_workdir.is_none())
                        .map(|split| split.tail.clone())
                })
                .or_else(|| authorized.clone())
        } else {
            authorized.clone()
        };
        if let Some(command) = shown_authorized.as_deref().filter(|c| !c.is_empty()) {
            let command_block = self.command_block(command, command);
            blocks.push(command_block);
        }
        if let Some(effective_text) = effective.filter(|value| !value.is_empty()) {
            let differs = authorized
                .as_deref()
                .is_none_or(|command| command.trim() != effective_text.trim());
            if differs || rewritten {
                let mut extras = LABEL_DISPLAY_ONLY.to_owned();
                if rewritten {
                    extras.push_str(LABEL_REWRITTEN);
                }
                let mut lines = self.command_block(effective_text, effective_text).lines;
                if let Some(first) = lines.first_mut() {
                    first.spans.push(dim_span(extras));
                }
                let block = BodyBlock::payload(
                    BlockKind::Command,
                    lines,
                    count_lines(effective_text),
                    effective_text.len(),
                    false,
                    false,
                );
                blocks.push(block);
            }
        }
        let workdir = explicit_workdir
            .map(str::to_owned)
            .or_else(|| leading_cd.map(|split| split.workdir.clone()));
        self.push_metadata(blocks, workdir, display);
    }

    fn push_display_metadata_blocks(&mut self, blocks: &mut Vec<BodyBlock>) {
        let display = self.details.display.as_ref();
        let effective = display.and_then(|d| d.effective_command.as_deref());
        if let Some(effective_text) = effective.filter(|value| !value.is_empty()) {
            let mut lines = vec![label_line(
                LABEL_EFFECTIVE,
                vec![
                    value_span(effective_text.to_owned()),
                    dim_span(LABEL_DISPLAY_ONLY),
                ],
            )];
            if display.is_some_and(|d| d.rewritten) {
                lines[0].spans.push(dim_span(LABEL_REWRITTEN));
            }
            blocks.push(BodyBlock::payload(
                BlockKind::Command,
                lines,
                count_lines(effective_text),
                effective_text.len(),
                false,
                false,
            ));
        }
        self.push_metadata(blocks, None, display);
    }

    fn push_metadata(
        &self,
        blocks: &mut Vec<BodyBlock>,
        implicit_workdir: Option<String>,
        display: Option<&PromptDisplay>,
    ) {
        let mut lines = Vec::new();
        let workdir = display
            .and_then(|d| d.workdir.clone())
            .or_else(|| self.details.facts.workdir.clone())
            .or_else(|| input_str(&self.model.input, &["workdir"]).map(str::to_owned))
            .or(implicit_workdir);
        if let Some(workdir) = workdir {
            lines.push(label_line(LABEL_WORKDIR, vec![value_span(workdir)]));
        }
        let timeout = display
            .and_then(|d| d.timeout)
            .or(self.details.facts.timeout)
            .or_else(|| self.model.input.get("timeout").and_then(Value::as_u64));
        if let Some(timeout) = timeout {
            lines.push(label_line(
                LABEL_TIMEOUT,
                vec![value_span(format!("{timeout}s"))],
            ));
        }
        let background = display
            .and_then(|d| d.background)
            .or(self.details.facts.background)
            .or_else(|| self.model.input.get("background").and_then(Value::as_bool));
        if let Some(background) = background {
            lines.push(label_line(
                LABEL_BACKGROUND,
                vec![value_span(if background { "true" } else { "false" })],
            ));
        }
        if let Some(metadata) = display.map(|d| &d.metadata) {
            for (key, value) in metadata {
                lines.push(label_line(
                    LABEL_METADATA,
                    vec![value_span(format!("{key} = {value}"))],
                ));
            }
        }
        if !lines.is_empty() {
            blocks.push(BodyBlock::new(BlockKind::Metadata, lines));
        }
    }

    fn command_block(&self, text: &str, _full: &str) -> BodyBlock {
        let total_lines = count_lines(text);
        let total_bytes = text.len();
        let (max_lines, max_bytes) = if self.expanded {
            (COMMAND_EXPANDED_MAX_LINES, COMMAND_EXPANDED_MAX_BYTES)
        } else {
            (COMMAND_COLLAPSED_MAX_LINES, COMMAND_COLLAPSED_MAX_BYTES)
        };
        if !self.expanded && total_lines > COMMAND_COLLAPSED_MAX_LINES {
            let summary = fold_summary(total_lines, total_bytes);
            return BodyBlock::payload(
                BlockKind::Command,
                vec![label_line(LABEL_COMMAND, vec![dim_span(summary)])],
                total_lines,
                total_bytes,
                false,
                true,
            );
        }
        let (bounded, truncated) = truncate_lines_bytes(text, max_lines, max_bytes);
        let mut lines = render_command_lines(
            &bounded,
            total_lines > 1,
            self.details.bash.as_ref(),
            self.width,
            self.can_highlight,
        );
        let counts = counts_text(total_lines, total_bytes, truncated);
        lines.push(label_line(LABEL_COMMAND, vec![dim_span(counts)]));
        BodyBlock::payload(
            BlockKind::Command,
            lines,
            total_lines,
            total_bytes,
            truncated,
            false,
        )
    }

    fn push_preview_blocks(&mut self, blocks: &mut Vec<BodyBlock>) {
        if is_bash(&self.model.tool) {
            return;
        }
        if let Some(preview) = &self.details.preview
            && !preview.lines.is_empty()
        {
            let (lines, total_lines, total_bytes, truncated, folded) =
                bounded_snapshot_lines(&preview.lines, self.expanded);
            blocks.push(BodyBlock::payload(
                BlockKind::Preview,
                lines,
                total_lines,
                total_bytes,
                truncated,
                folded,
            ));
            return;
        }
        match self.model.tool {
            ToolKey::Native(ref name) => match name.as_ref() {
                "edit" | "multiedit" | "edit_lines" | "insert_lines" => {
                    self.push_edit_preview(blocks, name.as_ref())
                }
                "write" => self.push_write_preview(blocks),
                "read" => self.push_read_preview(blocks),
                "webfetch" => self.push_webfetch_preview(blocks),
                _ => self.push_generic_json_preview(blocks),
            },
            ToolKey::McpTool { .. } | ToolKey::McpServer { .. } => self.push_mcp_preview(blocks),
            ToolKey::Wildcard => self.push_generic_json_preview(blocks),
        }
    }

    fn push_edit_preview(&self, blocks: &mut Vec<BodyBlock>, tool: &str) {
        let facts = &self.details.facts;
        let path = first_path(facts, &self.model.input);
        let mut header = Vec::new();
        if let Some(path) = &path {
            let mut text = path.clone();
            if let Some(range) = facts.ranges.first()
                && let Some(start) = range.start
            {
                text.push(':');
                text.push_str(&start.to_string());
                if let Some(end) = range.end
                    && end >= start
                {
                    text.push('-');
                    text.push_str(&end.to_string());
                }
            }
            header.push(label_line(
                if tool == "edit_lines" || tool == "insert_lines" {
                    "  edit  "
                } else {
                    "  file  "
                },
                vec![value_span(text)],
            ));
        }
        header.push(label_line(LABEL_SNIPPET, vec![dim_span("")]));
        let mut preview_lines = Vec::new();
        let mut total_lines = 0;
        let mut total_bytes = 0;
        let blocks_in: Vec<PromptDiffBlock> = if facts.diffs.is_empty() {
            input_diffs(&self.model.input, path.as_deref())
        } else {
            facts.diffs.clone()
        };
        if blocks_in.is_empty() {
            if let Some(old) = input_str(&self.model.input, &["old_string", "old", "expect"])
                && let Some(new) = input_str(&self.model.input, &["new_string", "new"])
            {
                preview_lines.extend(diff_lines(old, new));
                total_lines += count_lines(old) + count_lines(new);
                total_bytes += old.len() + new.len();
            }
        } else {
            for (index, diff) in blocks_in.iter().enumerate() {
                if index > 0 {
                    preview_lines.push(SnapshotLine::plain(ELLIPSIS.to_string()));
                }
                let (old, _) = truncate_bytes(diff.old.as_str(), COMMAND_EXPANDED_MAX_BYTES);
                let (new, _) = truncate_bytes(diff.new.as_str(), COMMAND_EXPANDED_MAX_BYTES);
                total_lines += count_lines(&diff.old) + count_lines(&diff.new);
                total_bytes += diff.old.len() + diff.new.len();
                preview_lines.extend(diff_lines(&old, &new));
            }
        }
        let (display, total_lines, total_bytes, truncated, folded) = bound_payload_lines(
            preview_lines,
            total_lines.max(1),
            total_bytes,
            self.expanded,
        );
        header.extend(display);
        blocks.push(BodyBlock::payload(
            BlockKind::Preview,
            header,
            total_lines,
            total_bytes,
            truncated,
            folded,
        ));
    }

    fn push_write_preview(&self, blocks: &mut Vec<BodyBlock>) {
        let path = first_path(&self.details.facts, &self.model.input);
        let content = input_str(&self.model.input, &["content"]).unwrap_or("");
        let append = self.model.input.get("append").and_then(Value::as_bool);
        let mut header = Vec::new();
        if let Some(path) = &path {
            let mut spans = vec![value_span(path.clone())];
            if let Some(append) = append {
                spans.push(dim_span(if append {
                    format!(" ({LABEL_APPEND})")
                } else {
                    format!(" ({LABEL_REPLACE})")
                }));
            }
            header.push(label_line("  file  ", spans));
        } else if let Some(append) = append {
            header.push(label_line(
                "  intent",
                vec![value_span(if append {
                    LABEL_APPEND
                } else {
                    LABEL_REPLACE
                })],
            ));
        }
        header.push(label_line(LABEL_SNIPPET, vec![dim_span("")]));
        let (bounded, _) = truncate_bytes(content, COMMAND_EXPANDED_MAX_BYTES);
        let (preview_lines, total_lines, total_bytes, truncated, folded) =
            content_diff_lines(&bounded, content, self.expanded);
        header.extend(preview_lines);
        blocks.push(BodyBlock::payload(
            BlockKind::Preview,
            header,
            total_lines,
            total_bytes,
            truncated,
            folded,
        ));
    }

    fn push_read_preview(&self, blocks: &mut Vec<BodyBlock>) {
        let path = first_path(&self.details.facts, &self.model.input);
        let mut lines = Vec::new();
        if let Some(path) = path {
            lines.push(label_line("  file  ", vec![value_span(path)]));
        }
        let range = self
            .details
            .facts
            .ranges
            .first()
            .cloned()
            .or_else(|| read_range_from_input(&self.model.input));
        if let Some(range) = range {
            lines.push(label_line("  range ", vec![value_span(range_text(&range))]));
        }
        if !lines.is_empty() {
            blocks.push(BodyBlock::new(BlockKind::Preview, lines));
        }
    }

    fn push_webfetch_preview(&self, blocks: &mut Vec<BodyBlock>) {
        let url = input_str(&self.model.input, &["url"]);
        let method = input_str(&self.model.input, &["method"]).unwrap_or(DEFAULT_FETCH_METHOD);
        let format = self
            .model
            .input
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_FETCH_FORMAT);
        let mut lines = Vec::new();
        if let Some(url) = url {
            lines.push(label_line("  url   ", vec![value_span(url.to_owned())]));
        }
        lines.push(label_line("  method", vec![value_span(method.to_owned())]));
        lines.push(label_line("  format", vec![value_span(format.to_owned())]));
        blocks.push(BodyBlock::new(BlockKind::Preview, lines));
    }

    fn push_mcp_preview(&self, blocks: &mut Vec<BodyBlock>) {
        let Some(object) = self.model.input.as_object() else {
            self.push_generic_json_preview(blocks);
            return;
        };
        let mut lines = Vec::new();
        let mut total_lines = 0;
        let mut total_bytes = 0;
        for (key, value) in object {
            match value {
                Value::String(text) => {
                    let (text, _) = truncate_bytes(text, MCP_NESTED_MAX_BYTES);
                    lines.push(label_line(
                        "  args  ",
                        vec![value_span(format!("{key} = {text}"))],
                    ));
                    total_lines += 1;
                    total_bytes += key.len() + text.len() + 3;
                }
                Value::Number(_) | Value::Bool(_) | Value::Null => {
                    let text = value.to_string();
                    lines.push(label_line(
                        "  args  ",
                        vec![value_span(format!("{key} = {text}"))],
                    ));
                    total_lines += 1;
                    total_bytes += key.len() + text.len() + 3;
                }
                Value::Array(_) | Value::Object(_) => {
                    let pretty = serde_json::to_string_pretty(value).unwrap_or_default();
                    let (pretty, _) = truncate_bytes(&pretty, MCP_NESTED_MAX_BYTES);
                    let mut nested = pretty.lines();
                    lines.push(label_line("  args  ", vec![value_span(format!("{key} ="))]));
                    total_lines += 1;
                    total_bytes += key.len() + 4;
                    for line in nested.by_ref() {
                        lines.push(SnapshotLine::plain(format!("    {line}")));
                        total_lines += 1;
                        total_bytes += line.len();
                    }
                }
            }
        }
        if lines.is_empty() {
            return;
        }
        let (lines, total_lines, total_bytes, truncated, folded) =
            bound_payload_lines(lines, total_lines, total_bytes, self.expanded);
        blocks.push(BodyBlock::payload(
            BlockKind::Preview,
            lines,
            total_lines,
            total_bytes,
            truncated,
            folded,
        ));
    }

    fn push_generic_json_preview(&self, blocks: &mut Vec<BodyBlock>) {
        if self.model.input.is_null() {
            return;
        }
        if self.model.input.as_object().is_some_and(|o| o.is_empty())
            && !matches!(self.model.tool, ToolKey::Native(ref name) if name.as_ref() == "bash")
        {
            return;
        }
        let pretty = serde_json::to_string_pretty(&self.model.input).unwrap_or_default();
        let (bounded, _) = truncate_bytes(&pretty, JSON_MAX_BYTES);
        let total_lines = count_lines(&pretty);
        let total_bytes = pretty.len();
        let full_lines: Vec<SnapshotLine> = bounded
            .lines()
            .map(|line| SnapshotLine::plain(format!("  {line}")))
            .collect();
        let (lines, total_lines, total_bytes, truncated, folded) =
            bound_payload_lines(full_lines, total_lines, total_bytes, self.expanded);
        let truncated = truncated || truncated_to_bytes(&pretty, JSON_MAX_BYTES);
        blocks.push(BodyBlock::payload(
            BlockKind::Preview,
            lines,
            total_lines,
            total_bytes,
            truncated,
            folded,
        ));
    }

    fn push_scope_blocks(&self, blocks: &mut Vec<BodyBlock>) {
        let scopes = unique_scopes(&self.details.scope_rules, &self.model.scopes);
        let mut scope_lines = Vec::new();
        for (index, scope) in scopes.iter().enumerate() {
            let label = if index == 0 {
                LABEL_SCOPE
            } else {
                LABEL_SCOPE_CONT
            };
            let mapped =
                rule_for_scope(&self.details.scope_rules, scope).filter(|rule| widens(rule, scope));
            let text = match mapped {
                Some(rule) => format!("{scope} → {rule}"),
                None => scope.clone(),
            };
            scope_lines.push(label_line(label, vec![value_span(text)]));
        }
        if !scope_lines.is_empty() {
            blocks.push(BodyBlock::new(BlockKind::Scopes, scope_lines));
        }

        let mut rules: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for mapping in &self.details.scope_rules {
            if let Some(rule) = &mapping.rule
                && widens(rule, &mapping.scope)
                && seen.insert(rule.clone())
            {
                rules.push(rule.clone());
            }
        }
        for rule in &self.details.allow_scopes {
            let mapped: Vec<&str> = self
                .details
                .scope_rules
                .iter()
                .filter(|mapping| mapping.rule.as_deref() == Some(rule.as_str()))
                .map(|mapping| mapping.scope.as_str())
                .collect();
            if !mapped.is_empty() {
                if mapped.iter().any(|scope| widens(rule, scope)) && seen.insert(rule.clone()) {
                    rules.push(rule.clone());
                }
                continue;
            }
            if self.model.scopes.iter().any(|scope| scope == rule) || !rule.contains('*') {
                continue;
            }
            if seen.insert(rule.clone()) {
                rules.push(rule.clone());
            }
        }
        let rule_lines: Vec<SnapshotLine> = rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let label = if index == 0 {
                    LABEL_RULE
                } else {
                    LABEL_SCOPE_CONT
                };
                let mut spans = vec![value_span(rule.clone())];
                if is_broad_rule(rule) {
                    spans.push(dim_span(LABEL_BROAD));
                }
                label_line(label, spans)
            })
            .collect();
        if !rule_lines.is_empty() {
            blocks.push(BodyBlock::new(BlockKind::Rules, rule_lines));
        }
    }

    fn push_hint_blocks(&self, blocks: &mut Vec<BodyBlock>) {
        let Some(bash) = self.details.bash.as_ref() else {
            return;
        };
        let hints = effect_hints(bash.effects);
        if hints.is_empty() {
            return;
        }
        let lines = hints
            .into_iter()
            .map(|hint| label_line(LABEL_HINT, vec![value_span(hint)]))
            .collect();
        blocks.push(BodyBlock::new(BlockKind::Hints, lines));
    }
}

fn authorized_command(model: &PermissionPromptModel) -> Option<String> {
    model
        .input
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| model.scopes.first().map(String::as_str))
        .map(str::to_owned)
}

fn command_text(model: &PermissionPromptModel) -> Option<String> {
    if !is_bash(&model.tool) {
        return None;
    }
    authorized_command(model)
}

fn is_bash(tool: &ToolKey) -> bool {
    matches!(tool, ToolKey::Native(name) if name.as_ref() == "bash")
}

fn cause_lines(details: &maki_agent::PermissionPromptDetails) -> Vec<SnapshotLine> {
    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    for cause in &details.causes {
        let key = (
            cause.kind.as_str(),
            cause.scope.clone(),
            cause.detail.clone(),
        );
        if !seen.insert(key) {
            continue;
        }
        let mut text = cause.kind.as_str().to_owned();
        if let Some(scope) = &cause.scope {
            text.push_str(" · ");
            text.push_str(scope);
        }
        if let Some(detail) = &cause.detail {
            text.push_str(" · ");
            text.push_str(detail);
        }
        lines.push(label_line(LABEL_CAUSE, vec![value_span(text)]));
    }
    if lines.is_empty()
        && let Some(cause) = details.primary_cause()
    {
        lines.push(label_line(
            LABEL_CAUSE,
            vec![value_span(cause.kind.as_str().to_owned())],
        ));
    }
    lines
}

fn unique_scopes(scope_rules: &[maki_agent::PromptScopeRule], scopes: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let candidates = scopes
        .iter()
        .cloned()
        .chain(scope_rules.iter().map(|rule| rule.scope.clone()));
    for scope in candidates {
        if !scope.is_empty() && seen.insert(scope.clone()) {
            out.push(scope);
        }
    }
    out
}

fn unique_rule_lines(
    scope_rules: &[maki_agent::PromptScopeRule],
    allow_scopes: &[String],
    scopes: &[String],
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for rule in scope_rules.iter().filter_map(|rule| rule.rule.as_ref()) {
        if seen.insert(rule.clone()) {
            out.push(rule.clone());
        }
    }
    for rule in allow_scopes {
        if !scopes.contains(rule) && seen.insert(rule.clone()) {
            out.push(rule.clone());
        }
    }
    out
}

fn rule_for_scope(scope_rules: &[maki_agent::PromptScopeRule], scope: &str) -> Option<String> {
    scope_rules
        .iter()
        .find(|rule| rule.scope == scope)
        .and_then(|rule| rule.rule.clone())
}

fn widens(rule: &str, scope: &str) -> bool {
    let rule = rule.trim();
    let scope = scope.trim();
    !rule.is_empty() && rule != scope && (rule.contains('*') || rule.contains('?'))
}

fn effect_hints(effects: PromptEffectFacts) -> Vec<&'static str> {
    let mut hints = Vec::new();
    if effects.destructive {
        hints.push("contains a destructive command verb");
    }
    if effects.privileged {
        hints.push("runs a privilege-elevation command");
    }
    if effects.file_write {
        hints.push("redirects output or writes a file");
    }
    if effects.network {
        hints.push("uses a network command");
    }
    if effects.substitution {
        hints.push("contains command or subshell substitution");
    }
    if effects.loop_construct {
        hints.push("contains a loop construct");
    }
    hints
}

fn line_totals(lines: &[SnapshotLine]) -> (usize, usize, bool) {
    let bytes: usize = lines
        .iter()
        .flat_map(|line| &line.spans)
        .map(|span| span.text.len())
        .sum();
    let truncated = lines
        .iter()
        .flat_map(|line| &line.spans)
        .any(|span| span.text.contains(TRUNCATION_MARKER));
    (lines.len(), bytes, truncated)
}

fn value_span(text: impl Into<String>) -> SnapshotSpan {
    SnapshotSpan {
        text: text.into(),
        style: SpanStyle::Named("foreground".into()),
    }
}

fn dim_span(text: impl Into<String>) -> SnapshotSpan {
    SnapshotSpan {
        text: text.into(),
        style: SpanStyle::Named("tool_dim".into()),
    }
}

fn named_span(text: impl Into<String>, style: &str) -> SnapshotSpan {
    SnapshotSpan {
        text: text.into(),
        style: SpanStyle::Named(style.into()),
    }
}

fn label_line(label: &str, mut spans: Vec<SnapshotSpan>) -> SnapshotLine {
    spans.insert(
        0,
        SnapshotSpan {
            text: label.to_owned(),
            style: SpanStyle::Named("tool_dim".into()),
        },
    );
    SnapshotLine { spans }
}

fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.lines().count().max(1)
    }
}

fn truncate_bytes(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

fn truncated_to_bytes(text: &str, max_bytes: usize) -> bool {
    text.len() > max_bytes
}

fn truncate_lines_bytes(text: &str, max_lines: usize, max_bytes: usize) -> (String, bool) {
    let mut truncated = false;
    let mut out = String::new();
    for (index, line) in text.lines().enumerate() {
        if index >= max_lines {
            truncated = true;
            break;
        }
        let needed = line.len() + usize::from(index > 0);
        if out.len() + needed > max_bytes {
            let remaining = max_bytes.saturating_sub(out.len() + usize::from(index > 0));
            let (prefix, _) = truncate_bytes(line, remaining);
            if index > 0 {
                out.push('\n');
            }
            out.push_str(&prefix);
            truncated = true;
            break;
        }
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    if text.is_empty() {
        return (String::new(), false);
    }
    if !truncated && text.len() > out.len() && out.is_empty() {
        truncated = true;
    }
    (out, truncated)
}

fn counts_text(total_lines: usize, total_bytes: usize, truncated: bool) -> String {
    let line_word = if total_lines == 1 { "line" } else { "lines" };
    let mut text = format!("{total_lines} {line_word} · {total_bytes} bytes");
    if truncated {
        text.push_str(" ·");
        text.push_str(LABEL_TRUNCATED);
    }
    text
}

fn fold_summary(total_lines: usize, total_bytes: usize) -> String {
    if total_lines > 1 {
        format!("{total_lines} lines ·{LABEL_FOLD_EXPANDS}")
    } else {
        format!("{total_bytes} bytes ·{LABEL_FOLD_EXPANDS}")
    }
}

fn fold_line(summary: String) -> SnapshotLine {
    label_line("  …    ", vec![dim_span(summary)])
}

fn bound_payload_lines(
    lines: Vec<SnapshotLine>,
    total_lines: usize,
    total_bytes: usize,
    expanded: bool,
) -> (Vec<SnapshotLine>, usize, usize, bool, bool) {
    let (max_lines, max_bytes) = if expanded {
        (PREVIEW_EXPANDED_MAX_LINES, PREVIEW_EXPANDED_MAX_BYTES)
    } else {
        (PREVIEW_COLLAPSED_MAX_LINES, PREVIEW_COLLAPSED_MAX_BYTES)
    };
    if !expanded && total_lines > PREVIEW_COLLAPSED_MAX_LINES {
        return (
            vec![fold_line(fold_summary(total_lines, total_bytes))],
            total_lines,
            total_bytes,
            false,
            true,
        );
    }
    let mut out = Vec::new();
    let mut bytes = 0;
    let mut truncated = false;
    for line in lines {
        if out.len() >= max_lines {
            truncated = true;
            break;
        }
        let line_bytes: usize = line.spans.iter().map(|span| span.text.len()).sum();
        if bytes + line_bytes > max_bytes && !out.is_empty() {
            truncated = true;
            break;
        }
        if bytes + line_bytes > max_bytes {
            let remaining = max_bytes.saturating_sub(bytes);
            let mut spans = Vec::new();
            let mut used = 0;
            for span in line.spans {
                let (text, cut) = truncate_bytes(&span.text, remaining.saturating_sub(used));
                used += text.len();
                if !text.is_empty() {
                    spans.push(SnapshotSpan {
                        text,
                        style: span.style,
                    });
                }
                if cut {
                    spans.push(dim_span(TRUNCATION_MARKER));
                    truncated = true;
                    break;
                }
            }
            out.push(SnapshotLine { spans });
            break;
        }
        bytes += line_bytes;
        out.push(line);
    }
    if out.len() >= max_lines && total_lines > out.len() {
        truncated = true;
    }
    (out, total_lines, total_bytes, truncated, false)
}

fn bounded_snapshot_lines(
    lines: &[SnapshotLine],
    expanded: bool,
) -> (Vec<SnapshotLine>, usize, usize, bool, bool) {
    let (total_lines, total_bytes, _) = line_totals(lines);
    bound_payload_lines(lines.to_vec(), total_lines, total_bytes, expanded)
}

fn render_command_lines(
    command: &str,
    numbered: bool,
    bash: Option<&BashAnalysis>,
    width: u16,
    highlight: bool,
) -> Vec<SnapshotLine> {
    if command.is_empty() {
        return Vec::new();
    }
    let highlighted = if highlight {
        Some(highlight_lines(command))
    } else {
        None
    };
    let protected = bash
        .map(|bash| bash.protected_ranges.as_slice())
        .unwrap_or(&[]);
    let operators = bash.map(|bash| bash.operators.as_slice()).unwrap_or(&[]);
    let mut lines = Vec::new();
    let mut offset = 0usize;
    let source_lines: Vec<&str> = command.split('\n').collect();
    for (line_index, source_line) in source_lines.iter().enumerate() {
        let line_start = offset;
        let line_end = line_start + source_line.len();
        let protected_here = is_protected(line_start, protected);
        let spans: Vec<SnapshotSpan> = match &highlighted {
            Some(highlighted) => highlighted
                .get(line_index)
                .cloned()
                .unwrap_or_else(|| vec![value_span((*source_line).to_owned())]),
            None => vec![value_span((*source_line).to_owned())],
        };
        let wrapped = if protected_here {
            vec![spans]
        } else {
            wrap_styled_line(&spans, line_start, width, protected, operators)
        };
        for (row_index, row) in wrapped.into_iter().enumerate() {
            let mut out_spans = Vec::new();
            if numbered {
                if row_index == 0 {
                    out_spans.push(dim_span(format!("{:>3} ", line_index + 1)));
                } else {
                    out_spans.push(dim_span("    "));
                }
            } else if row_index > 0 {
                out_spans.extend(row);
                lines.push(SnapshotLine { spans: out_spans });
                continue;
            }
            out_spans.extend(row);
            lines.push(SnapshotLine { spans: out_spans });
        }
        offset = line_end + 1;
        let _ = line_end;
    }
    lines
}

fn highlight_lines(text: &str) -> Vec<Vec<SnapshotSpan>> {
    let blocks = maki_highlight::highlight_block("bash", text);
    blocks
        .iter()
        .map(|line| {
            if line.is_empty() {
                return vec![value_span("")];
            }
            line.iter()
                .map(|segment| SnapshotSpan {
                    text: segment.text.clone(),
                    style: SpanStyle::Inline(InlineStyle {
                        fg: Some(segment_color_to_span(segment.fg)),
                        bold: segment.bold,
                        italic: segment.italic,
                        underline: segment.underline,
                        ..Default::default()
                    }),
                })
                .collect()
        })
        .collect()
}

fn segment_color_to_span(color: maki_highlight::SegmentColor) -> SpanColor {
    match color {
        maki_highlight::SegmentColor::Rgb(rgb) => SpanColor::Rgb(rgb),
        maki_highlight::SegmentColor::Ansi(index) => SpanColor::Ansi(index),
        maki_highlight::SegmentColor::Default => SpanColor::Default(DefaultColor::Default),
    }
}

fn is_protected(position: usize, ranges: &[PromptTextRange]) -> bool {
    ranges
        .iter()
        .any(|range| position > range.start && position < range.end)
}

struct StyledChar {
    ch: char,
    style: SnapshotSpan,
}

fn flatten_spans(spans: &[SnapshotSpan]) -> Vec<StyledChar> {
    spans
        .iter()
        .flat_map(|span| {
            span.text.chars().map(move |ch| StyledChar {
                ch,
                style: SnapshotSpan {
                    text: String::new(),
                    style: span.style.clone(),
                },
            })
        })
        .collect()
}

fn spans_from_chars(chars: &[StyledChar]) -> Vec<SnapshotSpan> {
    let mut spans: Vec<SnapshotSpan> = Vec::new();
    for item in chars {
        if let Some(last) = spans.last_mut()
            && last.style == item.style.style
        {
            last.text.push(item.ch);
            continue;
        }
        spans.push(SnapshotSpan {
            text: item.ch.to_string(),
            style: item.style.style.clone(),
        });
    }
    spans
}

fn wrap_styled_line(
    spans: &[SnapshotSpan],
    line_start: usize,
    width: u16,
    protected: &[PromptTextRange],
    operators: &[PromptOperator],
) -> Vec<Vec<SnapshotSpan>> {
    let chars = flatten_spans(spans);
    if chars.is_empty() {
        return vec![spans.to_vec()];
    }
    let available = usize::from(width).max(1);
    let mut candidates = Vec::new();
    let mut byte_pos = line_start;
    for (index, item) in chars.iter().enumerate() {
        byte_pos += item.ch.len_utf8();
        let boundary = index + 1;
        if boundary >= chars.len() {
            continue;
        }
        let after_operator = operators.iter().any(|operator| operator.end == byte_pos);
        let after_space = item.ch.is_whitespace();
        if (after_operator || after_space) && !is_protected(byte_pos, protected) {
            candidates.push(boundary);
        }
    }
    let mut rows = Vec::new();
    let mut start = 0usize;
    let mut first_row = true;
    while start < chars.len() {
        let indent = if first_row { 0 } else { WRAP_INDENT };
        let limit = available.saturating_sub(indent).max(1);
        let mut used = 0usize;
        let mut end = start;
        while end < chars.len() {
            let ch_width = UnicodeWidthStr::width(chars[end].ch.to_string().as_str());
            if used + ch_width > limit && end > start {
                break;
            }
            used += ch_width;
            end += 1;
        }
        if end >= chars.len() {
            rows.push(if first_row {
                spans_from_chars(&chars[start..])
            } else {
                indent_spans(spans_from_chars(&chars[start..]))
            });
            break;
        }
        let chosen = candidates
            .iter()
            .copied()
            .filter(|boundary| *boundary > start && *boundary <= end)
            .max();
        let cut = match chosen {
            Some(cut) => cut,
            None => {
                let next = candidates
                    .iter()
                    .copied()
                    .find(|boundary| *boundary > start);
                match next {
                    Some(next) => next,
                    None => {
                        let mut hard = end;
                        if hard <= start {
                            hard = start + 1;
                        }
                        while hard > start + 1
                            && is_protected(
                                line_start
                                    + chars[..hard].iter().map(|c| c.ch.len_utf8()).sum::<usize>(),
                                protected,
                            )
                        {
                            hard -= 1;
                        }
                        hard
                    }
                }
            }
        };
        let slice = &chars[start..cut];
        let trimmed_end = slice
            .iter()
            .rposition(|item| !item.ch.is_whitespace())
            .map_or(start + 1, |idx| start + idx + 1);
        let row = spans_from_chars(&chars[start..trimmed_end]);
        rows.push(if first_row { row } else { indent_spans(row) });
        start = cut;
        while start < chars.len() && chars[start].ch.is_whitespace() {
            start += 1;
        }
        first_row = false;
    }
    if rows.is_empty() {
        vec![spans.to_vec()]
    } else {
        rows
    }
}

fn indent_spans(mut spans: Vec<SnapshotSpan>) -> Vec<SnapshotSpan> {
    spans.insert(0, value_span(" ".repeat(WRAP_INDENT)));
    spans
}

fn first_path(facts: &PromptToolFacts, input: &Value) -> Option<String> {
    facts
        .paths
        .first()
        .cloned()
        .or_else(|| input_str(input, &["path", "file_path", "filePath"]).map(str::to_owned))
}

fn input_str<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let object = input.as_object()?;
    keys.iter().find_map(|key| {
        object
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    })
}

fn input_diffs(input: &Value, path: Option<&str>) -> Vec<PromptDiffBlock> {
    let object = input.as_object();
    let diff_from = |value: &Value| -> Option<PromptDiffBlock> {
        let object = value.as_object()?;
        let old = ["old_string", "old", "expect"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str));
        let new = ["new_string", "new"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str));
        if old.is_none() && new.is_none() {
            return None;
        }
        Some(PromptDiffBlock {
            old: old.unwrap_or("").to_owned(),
            new: new.unwrap_or("").to_owned(),
            path: path.map(str::to_owned),
        })
    };
    if let Some(edits) = object
        .and_then(|o| o.get("edits"))
        .and_then(Value::as_array)
    {
        edits.iter().filter_map(diff_from).collect()
    } else {
        diff_from(input).into_iter().collect()
    }
}

fn diff_lines(old: &str, new: &str) -> Vec<SnapshotLine> {
    let hunks = compute_hunks(old, new);
    let mut lines = Vec::new();
    for (index, hunk) in hunks.iter().enumerate() {
        if index > 0 {
            lines.push(SnapshotLine::plain(ELLIPSIS.to_string()));
        }
        for line in &hunk.lines {
            match line {
                DiffLine::Unchanged(text) => {
                    lines.push(SnapshotLine {
                        spans: vec![dim_span(format!("  {text}"))],
                    });
                }
                DiffLine::Removed(spans) => {
                    lines.push(diff_change_line("- ", spans, "diff_old_sign", "diff_old"));
                }
                DiffLine::Added(spans) => {
                    lines.push(diff_change_line("+ ", spans, "diff_new_sign", "diff_new"));
                }
            }
        }
    }
    if lines.is_empty() {
        lines.push(SnapshotLine {
            spans: vec![dim_span("  (no changes)")],
        });
    }
    lines
}

fn diff_change_line(
    sign: &str,
    spans: &[maki_agent::diff::DiffSpan],
    sign_style: &str,
    body_style: &str,
) -> SnapshotLine {
    let mut out = vec![named_span(sign, sign_style)];
    for span in spans {
        out.push(named_span(span.text.clone(), body_style));
    }
    SnapshotLine { spans: out }
}

fn content_diff_lines(
    bounded: &str,
    full: &str,
    expanded: bool,
) -> (Vec<SnapshotLine>, usize, usize, bool, bool) {
    let total_lines = count_lines(full);
    let total_bytes = full.len();
    if !expanded && total_lines > PREVIEW_COLLAPSED_MAX_LINES {
        return (
            vec![fold_line(fold_summary(total_lines, total_bytes))],
            total_lines,
            total_bytes,
            false,
            true,
        );
    }
    let lines: Vec<SnapshotLine> = bounded
        .lines()
        .map(|line| SnapshotLine {
            spans: vec![
                named_span("+ ", "diff_new_sign"),
                named_span(line.to_owned(), "diff_new"),
            ],
        })
        .collect();
    let (max_lines, max_bytes) = if expanded {
        (PREVIEW_EXPANDED_MAX_LINES, PREVIEW_EXPANDED_MAX_BYTES)
    } else {
        (PREVIEW_COLLAPSED_MAX_LINES, PREVIEW_COLLAPSED_MAX_BYTES)
    };
    let (lines, _, _, truncated, _) =
        bound_payload_lines(lines, total_lines, total_bytes, expanded);
    let truncated = truncated || total_lines > max_lines || total_bytes > max_bytes;
    (lines, total_lines, total_bytes, truncated, false)
}

fn read_range_from_input(input: &Value) -> Option<PromptRange> {
    let object = input.as_object()?;
    let offset = object.get("offset").and_then(Value::as_i64)?;
    let limit = object.get("limit").and_then(Value::as_i64);
    let start = u64::try_from(offset).ok();
    let end = limit
        .and_then(|limit| u64::try_from(limit).ok())
        .filter(|limit| *limit > 0)
        .zip(start)
        .map(|(limit, start)| start.saturating_add(limit).saturating_sub(1));
    Some(PromptRange { start, end })
}

fn range_text(range: &PromptRange) -> String {
    match (range.start, range.end) {
        (Some(start), Some(end)) if end >= start => format!("{start}-{end}"),
        (Some(start), _) => start.to_string(),
        (None, Some(end)) => format!("..{end}"),
        (None, None) => "requested".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use maki_agent::types::{
        BashAnalysis, PermissionPromptDetails, PromptCause, PromptCauseKind, PromptDiffBlock,
        PromptDisplay, PromptEffectFacts, PromptHighlight, PromptLeadingCd, PromptOperator,
        PromptRange, PromptScopeRule, PromptTextRange, SnapshotLine, SpanStyle,
    };
    use maki_agent::{PermissionPromptModel, PromptToolFacts};
    use maki_config::ToolKey;
    use serde_json::json;

    use super::{
        BlockKind, COMMAND_COLLAPSED_MAX_LINES, build_body, effect_hints, wrap_styled_line,
    };

    fn bash_model(input: serde_json::Value, bash: BashAnalysis) -> PermissionPromptModel {
        PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("bash"),
            input,
            vec!["echo hi".into()],
            None,
            PermissionPromptDetails {
                bash: Some(bash),
                ..Default::default()
            },
        )
    }

    fn body_text(output: &super::BodyOutput) -> String {
        output
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .map(|span| span.text.as_str())
            .collect::<Vec<_>>()
            .join("")
    }

    #[test]
    fn description_and_fallback_render_in_blocks() {
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("edit"),
            json!({"path": "/tmp/a.txt", "old_string": "a", "new_string": "b"}),
            vec!["/tmp/a.txt".into()],
            None,
            PermissionPromptDetails::default(),
        );
        let output = build_body(&model, false, 80, 0);
        assert!(body_text(&output).contains("edit /tmp/a.txt"));
    }

    #[test]
    fn bash_command_shows_counts_workdir_and_metadata() {
        let mut bash = BashAnalysis {
            leading_cd: Some(PromptLeadingCd {
                workdir: "/tmp".into(),
                tail: "ls -la".into(),
            }),
            operators: vec![PromptOperator {
                text: "&&".into(),
                start: 8,
                end: 10,
            }],
            ..Default::default()
        };
        bash.effects = PromptEffectFacts::default();
        let model = bash_model(
            json!({"command": "cd /tmp && ls -la", "timeout": 30, "background": true}),
            bash,
        );
        let output = build_body(&model, false, 80, 0);
        let text = body_text(&output);
        assert!(text.contains("/tmp"));
        assert!(text.contains("ls -la"));
        assert!(text.contains("30s"));
        assert!(text.contains("true"));
        assert!(text.contains("1 line"));
        assert!(text.contains("bytes"));
    }

    #[test]
    fn bash_operator_wrap_uses_hanging_indent_and_preserves_quotes() {
        let command = "echo first && echo \"a b c d e f g h i j\" && echo last";
        let spans = vec![super::value_span(command.to_owned())];
        let quote_start = command.find('"').unwrap();
        let quote_end = command.rfind('"').unwrap() + 1;
        let operators: Vec<PromptOperator> = command
            .match_indices("&&")
            .map(|(start, text)| PromptOperator {
                text: text.to_owned(),
                start,
                end: start + text.len(),
            })
            .collect();
        assert_eq!(operators.len(), 2);
        let wrapped = wrap_styled_line(
            &spans,
            0,
            26,
            &[PromptTextRange {
                start: quote_start,
                end: quote_end,
            }],
            &operators,
        );
        assert!(wrapped.len() > 1);
        assert!(
            wrapped
                .iter()
                .skip(1)
                .all(|row| { row.first().map(|span| span.text.as_str()) == Some("    ") })
        );
        let joined: String = wrapped
            .iter()
            .flat_map(|row| row.iter())
            .map(|span| span.text.as_str())
            .collect();
        assert!(joined.contains("\"a b c d e f g h i j\""));
    }

    #[test]
    fn heredoc_lines_are_not_wrapped() {
        let command = "cat <<EOF\nthis is a very long heredoc body that must stay intact\nEOF";
        let bash = BashAnalysis {
            protected_ranges: vec![PromptTextRange {
                start: 9,
                end: command.len(),
            }],
            ..Default::default()
        };
        let model = bash_model(json!({"command": command}), bash);
        let output = build_body(&model, true, 20, 0);
        let text = body_text(&output);
        assert!(text.contains("this is a very long heredoc body that must stay intact"));
    }

    #[test]
    fn multiline_command_has_line_numbers() {
        let model = bash_model(
            json!({"command": "echo one\necho two"}),
            BashAnalysis::default(),
        );
        let text = body_text(&build_body(&model, false, 80, 0));
        assert!(text.contains("1 echo one") || text.contains("1  echo one"));
        assert!(text.contains("2 echo two") || text.contains("2  echo two"));
    }

    #[test]
    fn long_command_folds_and_expands_within_caps() {
        let lines: Vec<String> = (0..COMMAND_COLLAPSED_MAX_LINES + 5)
            .map(|i| format!("echo {i}"))
            .collect();
        let command = lines.join("\n");
        let model = bash_model(json!({"command": command}), BashAnalysis::default());
        let collapsed = body_text(&build_body(&model, false, 80, 0));
        assert!(collapsed.contains("expands"), "{collapsed}");
        assert!(collapsed.contains(&format!("{} lines", COMMAND_COLLAPSED_MAX_LINES + 5)));
        let expanded = body_text(&build_body(&model, true, 80, 0));
        assert!(expanded.contains("echo 0"));
    }

    #[test]
    fn huge_command_is_truncated_with_totals() {
        let command = "x".repeat(100_000);
        let model = bash_model(json!({"command": command}), BashAnalysis::default());
        let output = build_body(&model, true, 80, 0);
        let text = body_text(&output);
        assert!(text.contains("truncated"), "{text}");
        assert!(text.contains("100000 bytes") || text.contains("bytes"));
        assert!(output.lines.len() < 300);
    }

    #[test]
    fn precomputed_highlight_spans_are_preferred_when_fresh() {
        let mut model = bash_model(json!({"command": "echo hi"}), BashAnalysis::default());
        model.details.highlight = Some(PromptHighlight {
            theme_generation: 7,
            lines: vec![SnapshotLine::plain("precomputed body".to_string())],
        });
        let output = build_body(&model, false, 80, 7);
        assert_eq!(body_text(&output), "precomputed body");
        assert!(output.highlighted);
        let stale = build_body(&model, false, 80, 8);
        assert_ne!(body_text(&stale), "precomputed body");
    }

    #[test]
    fn scope_rules_dedupe_hide_exact_and_flag_broad() {
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("bash"),
            json!({"command": "cargo test && cargo build"}),
            vec![
                "cargo test".into(),
                "cargo test".into(),
                "cargo build".into(),
                "exact".into(),
            ],
            None,
            PermissionPromptDetails {
                allow_scopes: vec!["cargo *".into(), "exact".into(), "cargo *".into()],
                scope_rules: vec![
                    PromptScopeRule {
                        scope: "cargo test".into(),
                        rule: Some("cargo *".into()),
                        ..Default::default()
                    },
                    PromptScopeRule {
                        scope: "cargo test".into(),
                        rule: Some("cargo *".into()),
                        ..Default::default()
                    },
                    PromptScopeRule {
                        scope: "cargo build".into(),
                        rule: Some("cargo *".into()),
                        ..Default::default()
                    },
                    PromptScopeRule {
                        scope: "exact".into(),
                        rule: Some("exact".into()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        let output = build_body(&model, false, 80, 0);
        let text = body_text(&output);
        let scope_lines: Vec<String> = output
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Scopes)
            .flat_map(|block| &block.lines)
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        assert_eq!(scope_lines.len(), 3, "{scope_lines:?}");
        assert_eq!(
            scope_lines
                .iter()
                .filter(|line| line.contains("cargo test"))
                .count(),
            1
        );
        assert_eq!(
            scope_lines
                .iter()
                .filter(|line| line.contains("cargo build"))
                .count(),
            1
        );
        let rule_lines: Vec<String> = output
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Rules)
            .flat_map(|block| &block.lines)
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        assert_eq!(rule_lines.len(), 1, "{rule_lines:?}");
        assert!(rule_lines[0].contains("cargo *"));
        assert!(rule_lines[0].contains("[broad]"));
        assert!(!rule_lines.iter().any(|line| line.contains("exact")));
        assert!(text.contains("→"));
    }

    #[test]
    fn effect_hints_cover_syntax_and_benign_has_none() {
        let hints = effect_hints(PromptEffectFacts {
            destructive: true,
            file_write: true,
            network: true,
            privileged: true,
            substitution: true,
            loop_construct: true,
        });
        let joined = hints.join(" ");
        for needle in [
            "destructive",
            "privilege",
            "redirect",
            "network",
            "substitution",
            "loop",
        ] {
            assert!(joined.contains(needle), "{joined}");
        }
        assert!(effect_hints(PromptEffectFacts::default()).is_empty());
        let mut model = bash_model(
            json!({"command": "echo safe", "description": "dangerous sudo rm"}),
            BashAnalysis::default(),
        );
        model.details.facts.description = Some("dangerous sudo rm".into());
        let output = build_body(&model, false, 80, 0);
        assert!(!body_text(&output).contains("hint"));
    }

    #[test]
    fn edit_preview_shows_snippet_diff_without_file_io() {
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("edit"),
            json!({"path": "/definitely/missing.txt", "old_string": "old line", "new_string": "new line"}),
            vec!["/definitely/missing.txt".into()],
            None,
            PermissionPromptDetails {
                facts: PromptToolFacts {
                    paths: vec!["/definitely/missing.txt".into()],
                    diffs: vec![PromptDiffBlock {
                        old: "old line".into(),
                        new: "new line".into(),
                        path: Some("/definitely/missing.txt".into()),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let text = body_text(&build_body(&model, false, 80, 0));
        assert!(text.contains("/definitely/missing.txt"));
        assert!(text.contains("- old line"));
        assert!(text.contains("+ new line"));
        assert!(text.contains("snippet"));
    }

    #[test]
    fn write_preview_labels_append_and_snippet() {
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("write"),
            json!({"path": "/tmp/a", "content": "hello\nworld", "append": true}),
            vec!["/tmp/a".into()],
            None,
            PermissionPromptDetails::default(),
        );
        let text = body_text(&build_body(&model, false, 80, 0));
        assert!(text.contains("append"));
        assert!(text.contains("snippet"));
        assert!(text.contains("+ hello"));
        assert!(text.contains("+ world"));
    }

    #[test]
    fn mcp_webfetch_read_and_generic_previews() {
        let mcp = ToolKey::McpTool {
            server: "srv".into(),
            tool: "probe".into(),
        };
        let model = PermissionPromptModel::new(
            "id".into(),
            mcp,
            json!({"query": "hi", "nested": {"a": 1}}),
            vec!["{}".into()],
            None,
            PermissionPromptDetails::default(),
        );
        let text = body_text(&build_body(&model, false, 80, 0));
        assert!(text.contains("query = hi"));
        assert!(text.contains("nested ="));
        assert!(text.contains("\"a\": 1"));

        let web = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("webfetch"),
            json!({"url": "https://example.com", "format": "text"}),
            vec!["https://example.com".into()],
            None,
            PermissionPromptDetails::default(),
        );
        let text = body_text(&build_body(&web, false, 80, 0));
        assert!(text.contains("https://example.com"));
        assert!(text.contains("GET"));
        assert!(text.contains("text"));

        let read = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("read"),
            json!({"path": "/tmp/a", "offset": 5, "limit": 3}),
            vec!["/tmp/a".into()],
            None,
            PermissionPromptDetails {
                facts: PromptToolFacts {
                    paths: vec!["/tmp/a".into()],
                    ranges: vec![PromptRange {
                        start: Some(5),
                        end: Some(7),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let text = body_text(&build_body(&read, false, 80, 0));
        assert!(text.contains("/tmp/a"));
        assert!(text.contains("5-7"));

        let unknown = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("custom"),
            json!({"alpha": 1, "beta": [1, 2]}),
            vec!["x".into()],
            None,
            PermissionPromptDetails::default(),
        );
        let text = body_text(&build_body(&unknown, false, 80, 0));
        assert!(text.contains("\"alpha\": 1"));
        assert!(text.contains("\"beta\""));
    }

    #[test]
    fn effective_command_is_marked_display_only_and_keeps_scopes() {
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("bash"),
            json!({"command": "cd /tmp && ls"}),
            vec!["cd /tmp && ls".into()],
            None,
            PermissionPromptDetails {
                bash: Some(BashAnalysis {
                    leading_cd: Some(PromptLeadingCd {
                        workdir: "/tmp".into(),
                        tail: "ls".into(),
                    }),
                    ..Default::default()
                }),
                display: Some(PromptDisplay {
                    effective_command: Some("ls".into()),
                    workdir: Some("/tmp".into()),
                    rewritten: true,
                    ..Default::default()
                }),
                scope_rules: vec![PromptScopeRule {
                    scope: "cd /tmp && ls".into(),
                    rule: Some("cd *".into()),
                    ..Default::default()
                }],
                allow_scopes: vec!["cd *".into()],
                ..Default::default()
            },
        );
        let output = build_body(&model, false, 80, 0);
        let text = body_text(&output);
        assert!(text.contains("display-only"), "{text}");
        assert!(text.contains("rewritten"), "{text}");
        assert!(text.contains("cd /tmp && ls"));
        assert!(text.contains("cd *"));
    }

    #[test]
    fn governance_blocks_never_fold_even_with_large_payloads() {
        let content = (0..500)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("write"),
            json!({"path": "/tmp/a", "content": content}),
            vec!["/tmp/a".into(), "b".into(), "c".into()],
            None,
            PermissionPromptDetails {
                allow_scopes: vec!["/tmp/**".into()],
                scope_rules: vec![PromptScopeRule {
                    scope: "/tmp/a".into(),
                    rule: Some("/tmp/**".into()),
                    ..Default::default()
                }],
                warnings: vec!["be careful".into()],
                causes: vec![PromptCause::at_scope(
                    PromptCauseKind::PluginEscalation,
                    "/tmp/a",
                )],
                ..Default::default()
            },
        );
        let collapsed = build_body(&model, false, 80, 0);
        let expanded = build_body(&model, true, 80, 0);
        for output in [&collapsed, &expanded] {
            let text = body_text(output);
            assert!(text.contains("/tmp/a"));
            assert!(text.contains("/tmp/**"));
            assert!(text.contains("[broad]"));
            assert!(text.contains("be careful"));
            assert!(text.contains("plugin_escalation"));
            assert!(
                output
                    .blocks
                    .iter()
                    .filter(|block| block.kind == BlockKind::Preview)
                    .all(|block| block.folded
                        || block
                            .lines
                            .iter()
                            .all(|l| !l.spans.iter().any(|s| s.text.contains("line 499"))))
            );
            assert!(
                output
                    .blocks
                    .iter()
                    .filter(|block| block.governance)
                    .all(|block| !block.folded)
            );
        }
    }

    #[test]
    fn inline_style_is_used_for_highlighted_bash() {
        let model = bash_model(json!({"command": "echo hi"}), BashAnalysis::default());
        let output = build_body(&model, false, 80, 0);
        assert!(
            output
                .lines
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| matches!(span.style, SpanStyle::Inline(_)))
        );
    }

    #[test]
    fn theme_change_invalidates_precomputed_spans() {
        let mut model = bash_model(json!({"command": "echo hi"}), BashAnalysis::default());
        model.details.highlight = Some(PromptHighlight {
            theme_generation: 1,
            lines: vec![SnapshotLine::plain("old theme".to_string())],
        });
        assert_eq!(body_text(&build_body(&model, false, 80, 1)), "old theme");
        assert_ne!(body_text(&build_body(&model, false, 80, 2)), "old theme");
    }
}
