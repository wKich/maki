use std::collections::BTreeMap;

use maki_config::ToolKey;
use maki_storage::id::SessionRef;
use serde_json::Value;
use tree_sitter::{Node, Parser};

use crate::types::{
    BashAnalysis, PermissionPromptDetails, PromptCause, PromptDiffBlock, PromptDisplay,
    PromptEffectFacts, PromptHeredoc, PromptLeadingCd, PromptOperator, PromptProjection,
    PromptRange, PromptRedirect, PromptScopeRule, PromptTextRange, PromptToolFacts,
};

pub const BASH_TOOL_NAME: &str = "bash";
pub const DESCRIPTION_MAX_CHARS: usize = 120;
pub const DESCRIPTION_TRUNCATION_MARKER: &str = "…";
const MAX_FACT_TEXT_BYTES: usize = 4096;
const MAX_FACT_CONTENT_BYTES: usize = 64 * 1024;
const REDIRECT_OPS: [&str; 10] = ["<<-", "<<<", ">>", ">&", "<&", "<>", ">|", "<<", ">", "<"];
const COMPLEX_NODE_KINDS: [&str; 4] = [
    "command_substitution",
    "process_substitution",
    "subshell",
    "arithmetic_expansion",
];
const LOOP_NODE_KINDS: [&str; 4] = [
    "for_statement",
    "c_style_for_statement",
    "while_statement",
    "until_statement",
];
const PROTECTED_NODE_KINDS: [&str; 6] = [
    "string",
    "raw_string",
    "ansi_c_string",
    "heredoc_body",
    "heredoc_redirect",
    "comment",
];
const WALK_THROUGH_KINDS: [&str; 4] = ["program", "list", "pipeline", "redirected_statement"];
const REDIRECT_KINDS: [&str; 2] = ["file_redirect", "herestring_redirect"];
const HEREDOC_KIND: &str = "heredoc_redirect";
const PIPELINE_KIND: &str = "pipeline";
const EDIT_OLD_KEYS: [&str; 2] = ["old_string", "old"];
const EDIT_NEW_KEYS: [&str; 2] = ["new_string", "new"];
const PATH_KEYS: [&str; 3] = ["path", "file_path", "filePath"];
const DESTRUCTIVE_VERBS: [&str; 14] = [
    "rm", "rmdir", "mv", "dd", "mkfs", "shred", "truncate", "chmod", "chown", "chgrp", "kill",
    "pkill", "killall", "unlink",
];
const FILE_WRITE_VERBS: [&str; 7] = ["tee", "touch", "mkdir", "cp", "install", "ln", "truncate"];
const NETWORK_VERBS: [&str; 12] = [
    "curl", "wget", "nc", "netcat", "ncat", "ssh", "scp", "sftp", "rsync", "ftp", "telnet", "socat",
];
const PRIVILEGED_VERBS: [&str; 5] = ["sudo", "doas", "su", "pkexec", "runuser"];
const CD_FORBIDDEN_PLAIN: &str = "<>&|;$`()*?[]{}\\\"'";
const CD_FORBIDDEN_DRIVE: &str = "<>&|;$`()*?[]{}\"'";

#[allow(clippy::too_many_arguments)]
pub fn build_details(
    tool: &ToolKey,
    input: &Value,
    _scopes: &[String],
    scope_rules: Vec<PromptScopeRule>,
    causes: Vec<PromptCause>,
    ask_reason: Option<&str>,
    session: Option<&SessionRef>,
    force_prompt: bool,
) -> PermissionPromptDetails {
    let (mut facts, bash) = tool_facts_and_bash(tool, input, force_prompt);
    facts.description = tool_description(tool, input, &facts, bash.as_ref());
    let display = display_from_facts(&facts);
    let allow_scopes = scope_rules
        .iter()
        .filter_map(|rule| rule.rule.clone())
        .collect();
    PermissionPromptDetails {
        allow_scopes,
        scope_rules,
        facts,
        bash,
        cause: causes.first().cloned(),
        causes,
        display,
        warnings: Vec::new(),
        session_id: session.map(|s| s.as_str().to_owned()).unwrap_or_default(),
        task_id: None,
        subagent_id: None,
        queue_depth: 0,
        project_answers: None,
        project_trusted: false,
        request_revision: 0,
        reason_is_content: ask_reason.is_some(),
        preview: None,
        highlight: None,
    }
}

fn display_from_facts(facts: &PromptToolFacts) -> Option<PromptDisplay> {
    let display = PromptDisplay {
        description: facts.description.clone(),
        workdir: facts.workdir.clone(),
        timeout: facts.timeout,
        background: facts.background,
        effective_command: None,
        rewritten: false,
        metadata: BTreeMap::new(),
    };
    (!display.is_empty()).then_some(display)
}

pub fn tool_facts_and_bash(
    tool: &ToolKey,
    input: &Value,
    forced: bool,
) -> (PromptToolFacts, Option<BashAnalysis>) {
    let facts = extract_tool_facts(input);
    let bash = is_bash(tool).then(|| {
        input_command(input).map_or_else(
            || BashAnalysis {
                forced,
                ..Default::default()
            },
            |command| {
                let mut analysis = analyze_bash(command, forced);
                if facts.workdir.is_some() {
                    analysis.leading_cd = None;
                }
                analysis
            },
        )
    });
    (facts, bash)
}

pub const PROJECTION_MAX_COMMAND_BYTES: usize = 4096;
pub const PROJECTION_MAX_WORKDIR_BYTES: usize = 1024;
pub const PROJECTION_MAX_DESCRIPTION_BYTES: usize = 512;
pub const PROJECTION_MAX_METADATA_ENTRIES: usize = 16;
pub const PROJECTION_MAX_METADATA_KEY_BYTES: usize = 64;
pub const PROJECTION_MAX_METADATA_VALUE_BYTES: usize = 256;

fn bounded_optional(text: Option<String>, max_bytes: usize) -> Option<String> {
    let text = text?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (bounded, _) = truncate_by_bytes(trimmed, max_bytes);
    (!bounded.is_empty()).then_some(bounded)
}

fn truncate_by_bytes(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

/// Bounds a projection supplied by a tool or plugin and drops empty fields.
/// An empty result is `None`, and oversized values are cut at a character
/// boundary instead of bloating the prompt event.
pub fn validate_projection(projection: PromptProjection) -> Option<PromptProjection> {
    sanitize(projection, None, None, false)
}

/// Like [`validate_projection`], and marks `rewritten` whenever the projected
/// command or workdir differs from the authorized input.
pub fn sanitize_projection(
    projection: PromptProjection,
    authorized_command: Option<&str>,
    authorized_workdir: Option<&str>,
) -> Option<PromptProjection> {
    sanitize(projection, authorized_command, authorized_workdir, true)
}

fn sanitize(
    projection: PromptProjection,
    authorized_command: Option<&str>,
    authorized_workdir: Option<&str>,
    derive_rewritten: bool,
) -> Option<PromptProjection> {
    let effective_command =
        bounded_optional(projection.effective_command, PROJECTION_MAX_COMMAND_BYTES);
    let workdir = bounded_optional(projection.workdir, PROJECTION_MAX_WORKDIR_BYTES);
    let description = bounded_optional(projection.description, PROJECTION_MAX_DESCRIPTION_BYTES);
    let mut metadata = BTreeMap::new();
    for (key, value) in projection.metadata {
        if metadata.len() >= PROJECTION_MAX_METADATA_ENTRIES {
            break;
        }
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let (key, _) = truncate_by_bytes(key, PROJECTION_MAX_METADATA_KEY_BYTES);
        let (value, _) = truncate_by_bytes(value.trim(), PROJECTION_MAX_METADATA_VALUE_BYTES);
        if !key.is_empty() {
            metadata.insert(key, value);
        }
    }
    let mut rewritten = projection.rewritten;
    if derive_rewritten {
        if let Some(command) = &effective_command
            && authorized_command.is_some_and(|authorized| authorized != command)
        {
            rewritten = true;
        }
        if let Some(workdir) = &workdir
            && authorized_workdir != Some(workdir.as_str())
        {
            rewritten = true;
        }
    }
    let result = PromptProjection {
        effective_command,
        workdir,
        description,
        timeout: projection.timeout,
        background: projection.background,
        rewritten,
        metadata,
    };
    (!result.is_empty()).then_some(result)
}

pub fn normalize_description(raw: &str, excluded: &[&str]) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if excluded.iter().any(|value| {
        let value = value.trim();
        !value.is_empty()
            && (value == trimmed || split_safe_cd(value).is_some_and(|(_, tail)| tail == trimmed))
    }) {
        return None;
    }
    let count = trimmed.chars().count();
    if count <= DESCRIPTION_MAX_CHARS {
        return Some(trimmed.to_owned());
    }
    let keep = DESCRIPTION_MAX_CHARS - 1;
    let prefix: String = trimmed.chars().take(keep).collect();
    Some(format!("{prefix}{DESCRIPTION_TRUNCATION_MARKER}"))
}

pub fn tool_description(
    tool: &ToolKey,
    input: &Value,
    facts: &PromptToolFacts,
    bash: Option<&BashAnalysis>,
) -> Option<String> {
    let command = input_command(input);
    let cd_tail = bash
        .and_then(|analysis| analysis.leading_cd.as_ref())
        .map(|split| split.tail.as_str());
    let excluded: Vec<&str> = command.into_iter().chain(cd_tail).collect();
    facts
        .description
        .as_deref()
        .and_then(|raw| normalize_description(raw, &excluded))
        .or_else(|| fallback_description(tool, input, facts))
}

pub fn fallback_description(
    tool: &ToolKey,
    input: &Value,
    facts: &PromptToolFacts,
) -> Option<String> {
    let path = facts
        .paths
        .first()
        .map(String::as_str)
        .or_else(|| input_str(input, &PATH_KEYS));
    let range = facts.ranges.first();
    let path_range = |path: &str| -> String {
        match range.and_then(|r| r.start.map(|start| (start, r.end))) {
            Some((start, Some(end))) if end >= start => format!("{path}:{start}-{end}"),
            Some((start, None)) => format!("{path}:{start}"),
            _ => path.to_owned(),
        }
    };
    match tool {
        ToolKey::Native(name) => match name.as_ref() {
            "edit" => path.map(|p| format!("edit {p}")),
            "multiedit" => path.map(|p| format!("multiedit {p}")),
            "edit_lines" | "insert_lines" => path.map(|p| format!("edit {}", path_range(p))),
            "write" => path.map(|p| format!("write {p}")),
            "read" => path.map(|p| format!("read {}", path_range(p))),
            "webfetch" => {
                let url = input_str(input, &["url"])?;
                match input.get("format").and_then(Value::as_str) {
                    Some(format) if format != "markdown" => Some(format!("{url} [{format}]")),
                    _ => Some(url.to_owned()),
                }
            }
            _ => None,
        },
        ToolKey::McpTool { .. } | ToolKey::McpServer { .. } => Some(tool.to_string()),
        ToolKey::Wildcard => None,
    }
}

fn input_str<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let object = input.as_object()?;
    keys.iter().find_map(|key| {
        object
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn is_bash(tool: &ToolKey) -> bool {
    matches!(tool, ToolKey::Native(name) if name.as_ref() == BASH_TOOL_NAME)
}

fn input_command(input: &Value) -> Option<&str> {
    input.get("command").and_then(Value::as_str)
}

fn extract_tool_facts(input: &Value) -> PromptToolFacts {
    let object = input.as_object();
    let text = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|key| {
            object
                .and_then(|o| o.get(*key))
                .and_then(Value::as_str)
                .map(|s| truncate_text(s.trim(), MAX_FACT_TEXT_BYTES))
                .filter(|s| !s.is_empty())
        })
    };
    let description = text(&["description"]);
    let workdir = text(&["workdir"]);
    let timeout = object
        .and_then(|o| o.get("timeout"))
        .and_then(Value::as_u64);
    let background = object
        .and_then(|o| o.get("background"))
        .and_then(Value::as_bool);
    let mut paths = Vec::new();
    for key in PATH_KEYS {
        if let Some(path) = text(&[key]) {
            paths.push(path);
        }
    }
    if let Some(list) = object
        .and_then(|o| o.get("paths"))
        .and_then(Value::as_array)
    {
        for path in list.iter().filter_map(Value::as_str) {
            let path = truncate_text(path.trim(), MAX_FACT_TEXT_BYTES);
            if !path.is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    let mut ranges = Vec::new();
    if let Some(offset) = object.and_then(|o| o.get("offset")).and_then(Value::as_i64) {
        let limit = object.and_then(|o| o.get("limit")).and_then(Value::as_i64);
        let start = u64::try_from(offset).ok();
        let end = u64::try_from(limit.unwrap_or(0))
            .ok()
            .filter(|limit| *limit > 0)
            .zip(start)
            .map(|(limit, start)| start.saturating_add(limit).saturating_sub(1));
        if start.is_some() || end.is_some() {
            ranges.push(PromptRange { start, end });
        }
    }
    if let (Some(start), Some(end)) = (
        object.and_then(|o| o.get("start")).and_then(Value::as_u64),
        object.and_then(|o| o.get("end")).and_then(Value::as_u64),
    ) && !ranges
        .iter()
        .any(|r| r.start == Some(start) && r.end == Some(end))
    {
        ranges.push(PromptRange {
            start: Some(start),
            end: Some(end),
        });
    }
    if let Some(line) = object.and_then(|o| o.get("line")).and_then(Value::as_u64) {
        ranges.push(PromptRange {
            start: Some(line),
            end: Some(line),
        });
    }
    let path = paths.first().cloned();
    let mut diffs = Vec::new();
    if let Some(edits) = object
        .and_then(|o| o.get("edits"))
        .and_then(Value::as_array)
    {
        for edit in edits {
            if let Some(block) = diff_from_object(edit, path.as_deref()) {
                diffs.push(block);
            }
        }
    } else if let Some(block) = diff_from_object(input, path.as_deref()) {
        diffs.push(block);
    }
    let content = object
        .and_then(|o| o.get("content"))
        .and_then(Value::as_str)
        .map(|s| truncate_text(s, MAX_FACT_CONTENT_BYTES));
    let append = object
        .and_then(|o| o.get("append"))
        .and_then(Value::as_bool);
    PromptToolFacts {
        description,
        workdir,
        timeout,
        background,
        paths,
        ranges,
        diffs,
        content,
        append,
    }
}

fn diff_from_object(value: &Value, path: Option<&str>) -> Option<PromptDiffBlock> {
    let object = value.as_object()?;
    let str_field = |keys: &[&str]| -> Option<&str> {
        keys.iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str))
    };
    let old = str_field(&EDIT_OLD_KEYS);
    let new = str_field(&EDIT_NEW_KEYS);
    let expect = object.get("expect").and_then(Value::as_str);
    let old = old.or(expect);
    if old.is_none() && new.is_none() {
        return None;
    }
    Some(PromptDiffBlock {
        old: truncate_text(old.unwrap_or(""), MAX_FACT_TEXT_BYTES),
        new: truncate_text(new.unwrap_or(""), MAX_FACT_TEXT_BYTES),
        path: path.map(str::to_owned),
    })
}

fn truncate_text(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn split_safe_cd(command: &str) -> Option<(String, String)> {
    let rest = command.strip_prefix("cd")?;
    let first = rest.chars().next()?;
    if !first.is_whitespace() {
        return None;
    }
    let after_cd = rest.trim_start_matches(char::is_whitespace);
    let token_end = after_cd.find(char::is_whitespace).unwrap_or(after_cd.len());
    let dir = &after_cd[..token_end];
    let is_drive = dir.len() >= 3
        && dir.as_bytes()[0].is_ascii_alphabetic()
        && dir.as_bytes()[1] == b':'
        && dir.as_bytes()[2] == b'\\';
    let forbidden = if is_drive {
        CD_FORBIDDEN_DRIVE
    } else {
        CD_FORBIDDEN_PLAIN
    };
    if dir.is_empty() || dir.chars().any(|c| forbidden.contains(c)) {
        return None;
    }
    if token_end == after_cd.len() {
        return None;
    }
    let after_dir = after_cd[token_end..].trim_start_matches(char::is_whitespace);
    let before_tail = after_dir.strip_prefix("&&")?;
    let tail_first = before_tail.chars().next()?;
    if !tail_first.is_whitespace() {
        return None;
    }
    let tail = before_tail.trim_start_matches(char::is_whitespace);
    (!tail.is_empty()).then(|| (dir.to_owned(), tail.to_owned()))
}

pub fn analyze_bash(command: &str, forced: bool) -> BashAnalysis {
    let Some(tree) = parse_bash(command) else {
        let mut analysis = BashAnalysis {
            steps: vec![command.trim().to_owned()],
            complex: true,
            forced,
            leading_cd: split_safe_cd(command)
                .map(|(workdir, tail)| PromptLeadingCd { workdir, tail }),
            ..Default::default()
        };
        analysis.operators = scan_operators(command, &[]);
        analysis.effects = effect_facts(&analysis, &command_words_from_text(command), false);
        return analysis;
    };
    let source = command.as_bytes();
    let root = tree.root_node();
    let mut analysis = BashAnalysis {
        complex: root.has_error(),
        forced,
        leading_cd: split_safe_cd(command).map(|(workdir, tail)| PromptLeadingCd { workdir, tail }),
        ..Default::default()
    };
    let mut words = Vec::new();
    let mut has_file_redirect = false;
    collect_analysis(
        root,
        source,
        &mut analysis,
        &mut words,
        &mut has_file_redirect,
    );
    if analysis.steps.is_empty() && !command.trim().is_empty() {
        analysis.steps.push(command.trim().to_owned());
    }
    analysis.operators = scan_operators(command, &analysis.protected_ranges);
    analysis.effects = effect_facts(&analysis, &words, has_file_redirect);
    analysis
}

fn parse_bash(command: &str) -> Option<tree_sitter::Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .ok()?;
    parser.parse(command, None)
}

fn node_text<'a>(node: Node<'_>, source: &'a [u8]) -> &'a str {
    node.utf8_text(source).unwrap_or("").trim()
}

fn child_text(node: Node<'_>, source: &[u8], kind: &str) -> Option<String> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| child.kind() == kind)
        .map(|child| {
            child
                .utf8_text(source)
                .unwrap_or("")
                .trim_end_matches('\n')
                .to_owned()
        })
}

fn split_redirect(text: &str) -> (String, String) {
    let trimmed = text.trim_start();
    let bytes = trimmed.as_bytes();
    let mut start = 0;
    while start < bytes.len() && bytes[start].is_ascii_digit() {
        start += 1;
    }
    let rest = &trimmed[start..];
    let Some(op) = REDIRECT_OPS.iter().find(|op| rest.starts_with(**op)) else {
        return (String::new(), trimmed.to_owned());
    };
    ((*op).to_owned(), rest[op.len()..].trim_start().to_owned())
}

fn collect_analysis(
    node: Node<'_>,
    source: &[u8],
    analysis: &mut BashAnalysis,
    words: &mut Vec<String>,
    has_file_redirect: &mut bool,
) {
    let kind = node.kind();
    if COMPLEX_NODE_KINDS.contains(&kind) {
        analysis.complex = true;
        analysis.effects.substitution = true;
    }
    if LOOP_NODE_KINDS.contains(&kind) {
        analysis.effects.loop_construct = true;
    }
    if PROTECTED_NODE_KINDS.contains(&kind) {
        let range = node.byte_range();
        if range.start < range.end {
            analysis.protected_ranges.push(PromptTextRange {
                start: range.start,
                end: range.end,
            });
        }
    }
    match kind {
        "command_name" | "word" => {
            let word = node_text(node, source);
            if !word.is_empty() {
                words.push(word.to_owned());
            }
        }
        HEREDOC_KIND => {
            let text = node_text(node, source);
            if !text.is_empty() {
                let delimiter = child_text(node, source, "heredoc_start")
                    .map(|text| text.trim().to_owned())
                    .unwrap_or_default();
                let body = child_text(node, source, "heredoc_body").unwrap_or_default();
                analysis.heredocs.push(text.to_owned());
                analysis.redirects.push(text.to_owned());
                analysis.redirect_details.push(PromptRedirect {
                    op: "<<".to_owned(),
                    target: delimiter.clone(),
                    text: text.to_owned(),
                });
                analysis.heredoc_details.push(PromptHeredoc {
                    delimiter,
                    body,
                    text: text.to_owned(),
                });
            }
        }
        kind if REDIRECT_KINDS.contains(&kind) => {
            let text = node_text(node, source);
            if !text.is_empty() {
                if kind != "herestring_redirect" && text.contains('>') {
                    *has_file_redirect = true;
                }
                let (op, target) = split_redirect(text);
                analysis.redirects.push(text.to_owned());
                analysis.redirect_details.push(PromptRedirect {
                    op,
                    target,
                    text: text.to_owned(),
                });
            }
        }
        PIPELINE_KIND => {
            let commands: Vec<String> = named_children(node)
                .filter(|child| child.kind() != "comment")
                .map(|child| node_text(child, source).to_owned())
                .filter(|text| !text.is_empty())
                .collect();
            if commands.len() > 1 {
                analysis.pipelines.push(commands);
            }
        }
        _ => {}
    }
    for child in named_children(node) {
        collect_analysis(child, source, analysis, words, has_file_redirect);
    }
    if kind != "program" {
        return;
    }
    analysis.steps = collect_steps(node, source);
}

fn named_children<'a>(node: Node<'a>) -> impl Iterator<Item = Node<'a>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .collect::<Vec<_>>()
        .into_iter()
}

fn collect_steps(node: Node<'_>, source: &[u8]) -> Vec<String> {
    if !WALK_THROUGH_KINDS.contains(&node.kind()) {
        let text = node_text(node, source);
        return (!text.is_empty())
            .then(|| text.to_owned())
            .into_iter()
            .collect();
    }
    let mut out = Vec::new();
    let mut redirects = Vec::new();
    for child in named_children(node) {
        let kind = child.kind();
        if kind == "comment" {
            continue;
        }
        if kind == HEREDOC_KIND || REDIRECT_KINDS.contains(&kind) {
            let text = node_text(child, source);
            if !text.is_empty() {
                redirects.push(text.to_owned());
            }
        } else {
            out.extend(collect_steps(child, source));
        }
    }
    if !redirects.is_empty() {
        let text = redirects.join(" ");
        if let Some(last) = out.last_mut() {
            last.push(' ');
            last.push_str(&text);
        } else {
            out.push(text);
        }
    }
    out
}

fn is_protected(position: usize, ranges: &[PromptTextRange]) -> bool {
    ranges
        .iter()
        .any(|range| position >= range.start && position < range.end)
}

fn scan_operators(command: &str, protected: &[PromptTextRange]) -> Vec<PromptOperator> {
    let bytes = command.as_bytes();
    let mut operators = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if is_protected(index, protected) {
            index += 1;
            continue;
        }
        let (text, len) = match &bytes[index..] {
            [b'&', b'&', ..] => ("&&", 2),
            [b'|', b'|', ..] => ("||", 2),
            [b';', ..] => (";", 1),
            [b'|', ..] => ("|", 1),
            _ => {
                index += 1;
                continue;
            }
        };
        operators.push(PromptOperator {
            text: text.to_owned(),
            start: index,
            end: index + len,
        });
        index += len;
    }
    operators
}

fn command_words_from_text(command: &str) -> Vec<String> {
    command
        .split(|c: char| c.is_whitespace() || ";&|".contains(c))
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn effect_facts(
    analysis: &BashAnalysis,
    words: &[String],
    has_file_redirect: bool,
) -> PromptEffectFacts {
    fn base(word: &str) -> &str {
        word.rsplit(['/', '\\'])
            .next()
            .unwrap_or(word)
            .trim_matches(|c| c == '"' || c == '\'')
    }
    let any_word = |verbs: &[&str]| {
        words
            .iter()
            .map(|word| base(word))
            .any(|word| verbs.contains(&word))
    };
    PromptEffectFacts {
        destructive: any_word(&DESTRUCTIVE_VERBS),
        file_write: has_file_redirect || any_word(&FILE_WRITE_VERBS),
        network: any_word(&NETWORK_VERBS),
        privileged: any_word(&PRIVILEGED_VERBS),
        substitution: analysis.effects.substitution,
        loop_construct: analysis.effects.loop_construct,
    }
}

#[cfg(test)]
mod tests {
    use maki_config::ToolKey;
    use serde_json::json;
    use test_case::test_case;

    use super::{
        DESCRIPTION_MAX_CHARS, DESCRIPTION_TRUNCATION_MARKER, analyze_bash, extract_tool_facts,
        fallback_description, normalize_description, split_safe_cd, tool_facts_and_bash,
    };
    use crate::types::PromptRange;

    #[test]
    fn bash_analysis_exposes_steps_pipelines_redirects_and_heredocs() {
        let analysis = analyze_bash(
            "echo hi | grep h > out.txt\ncat <<EOF\nbody\nEOF\ncd /tmp && ls",
            false,
        );
        assert!(!analysis.complex);
        assert!(analysis.steps.iter().any(|s| s.contains("echo hi")));
        assert!(analysis.steps.iter().any(|s| s.contains("cat <<EOF")));
        assert!(analysis.pipelines.iter().any(|p| p.len() == 2));
        assert!(analysis.redirects.iter().any(|r| r.contains("> out.txt")));
        assert!(analysis.heredocs.iter().any(|h| h.contains("<<EOF")));
    }

    #[test]
    fn bash_analysis_keeps_structured_redirects_heredocs_and_write_content() {
        let analysis = analyze_bash("printf x > out.txt\ncat <<EOF\nbody\nEOF", false);
        let redirect = analysis
            .redirect_details
            .iter()
            .find(|r| r.op == ">")
            .expect("file redirect details");
        assert_eq!(redirect.target, "out.txt");
        assert_eq!(redirect.text, "> out.txt");
        let heredoc = &analysis.heredoc_details[0];
        assert_eq!(heredoc.delimiter, "EOF");
        assert_eq!(heredoc.body, "body");
        assert!(heredoc.text.contains("<<EOF"));

        let (facts, _) = tool_facts_and_bash(
            &ToolKey::native("write"),
            &json!({"path": "/tmp/a.txt", "content": "hello\n", "append": true}),
            false,
        );
        assert_eq!(facts.content.as_deref(), Some("hello\n"));
        assert_eq!(facts.append, Some(true));
    }

    #[test]
    fn bash_analysis_reports_complex_unterminated_and_forced() {
        let analysis = analyze_bash("echo $(whoami", true);
        assert!(analysis.complex);
        assert!(analysis.forced);
        assert!(analysis.steps.iter().any(|s| s.contains("echo")));
    }

    #[test]
    fn bash_analysis_collects_operators_protected_ranges_and_effects() {
        let command = "sudo rm -rf /tmp/x && echo \"a && b\" > out.txt | cat";
        let analysis = analyze_bash(command, false);
        let op_texts: Vec<&str> = analysis
            .operators
            .iter()
            .map(|op| op.text.as_str())
            .collect();
        assert_eq!(op_texts, ["&&", "|"]);
        let quoted_amp = command.find("a && b").unwrap();
        assert!(
            analysis
                .protected_ranges
                .iter()
                .any(|range| range.start <= quoted_amp && range.end > quoted_amp)
        );
        let effects = analysis.effects;
        assert!(effects.destructive);
        assert!(effects.privileged);
        assert!(effects.file_write);
        assert!(!effects.network);
    }

    #[test]
    fn bash_analysis_marks_network_substitution_and_loops() {
        let analysis = analyze_bash(
            "curl https://example.com && for f in a b; do echo $f; done && echo $(date)",
            false,
        );
        assert!(analysis.effects.network);
        assert!(analysis.effects.substitution);
        assert!(analysis.effects.loop_construct);
    }

    #[test_case("cd /tmp && cargo test", Some(("/tmp", "cargo test")) ; "plain_dir")]
    #[test_case("cd C:\\work && dir", Some(("C:\\work", "dir")) ; "drive_dir")]
    #[test_case("cd \"a b\" && ls", None ; "quoted_dir")]
    #[test_case("cd src/* && ls", None ; "globbed_dir")]
    #[test_case("cd /tmp &&", None ; "no_tail")]
    #[test_case("cd /tmp; ls", None ; "no_and")]
    #[test_case("xcd /tmp && ls", None ; "not_cd")]
    fn safe_leading_cd_splits(input: &str, expected: Option<(&str, &str)>) {
        let got = split_safe_cd(input);
        assert_eq!(
            got.as_ref()
                .map(|(dir, tail)| (dir.as_str(), tail.as_str())),
            expected
        );
    }

    #[test]
    fn leading_cd_is_exposed_on_bash_analysis_unless_workdir_is_explicit() {
        let (_, bash) = tool_facts_and_bash(
            &ToolKey::native("bash"),
            &json!({"command": "cd /tmp && ls"}),
            false,
        );
        let split = bash.expect("bash").leading_cd.expect("leading cd");
        assert_eq!(split.workdir, "/tmp");
        assert_eq!(split.tail, "ls");

        let (_, bash) = tool_facts_and_bash(
            &ToolKey::native("bash"),
            &json!({"command": "cd /tmp && ls", "workdir": "/var"}),
            false,
        );
        assert!(bash.expect("bash").leading_cd.is_none());
    }

    #[test]
    fn description_normalization_trims_rejects_and_caps() {
        assert_eq!(
            normalize_description("  run tests  ", &[]).as_deref(),
            Some("run tests")
        );
        assert_eq!(normalize_description("   ", &[]), None);
        assert_eq!(normalize_description("cargo test", &["cargo test"]), None);
        assert_eq!(normalize_description("ls", &["cd /tmp && ls"]), None);
        let long = "x".repeat(DESCRIPTION_MAX_CHARS + 10);
        let capped = normalize_description(&long, &[]).expect("capped");
        assert_eq!(capped.chars().count(), DESCRIPTION_MAX_CHARS);
        assert!(capped.ends_with(DESCRIPTION_TRUNCATION_MARKER));
    }

    #[test]
    fn bash_description_rejects_command_and_cd_tail() {
        let (mut facts, bash) = tool_facts_and_bash(
            &ToolKey::native("bash"),
            &json!({"command": "cd /tmp && ls", "description": "ls"}),
            false,
        );
        facts.description = super::tool_description(
            &ToolKey::native("bash"),
            &json!({"command": "cd /tmp && ls", "description": "ls"}),
            &facts,
            bash.as_ref(),
        );
        assert!(facts.description.is_none());
    }

    #[test]
    fn projection_validation_bounds_and_marks_rewrites() {
        let valid = crate::types::PromptDisplay {
            effective_command: Some("ls -la".into()),
            workdir: Some("/tmp".into()),
            description: Some("list files".into()),
            rewritten: false,
            metadata: [("source".into(), "rtk".into())].into_iter().collect(),
            ..Default::default()
        };
        let validated = super::sanitize_projection(valid.clone(), Some("cd /tmp && ls -la"), None)
            .expect("valid projection");
        assert_eq!(validated.effective_command.as_deref(), Some("ls -la"));
        assert_eq!(validated.workdir.as_deref(), Some("/tmp"));
        assert!(validated.rewritten);
        assert!(super::validate_projection(crate::types::PromptDisplay::default()).is_none());

        let oversized = crate::types::PromptDisplay {
            effective_command: Some("x".repeat(10_000)),
            workdir: Some("y".repeat(10_000)),
            description: Some("z".repeat(10_000)),
            metadata: (0..40)
                .map(|i| (format!("key{i}"), "v".repeat(1000)))
                .collect(),
            ..Default::default()
        };
        let validated = super::validate_projection(oversized).expect("bounded projection");
        assert!(validated.effective_command.unwrap().len() <= super::PROJECTION_MAX_COMMAND_BYTES);
        assert!(validated.workdir.unwrap().len() <= super::PROJECTION_MAX_WORKDIR_BYTES);
        assert!(validated.description.unwrap().len() <= super::PROJECTION_MAX_DESCRIPTION_BYTES);
        assert_eq!(
            validated.metadata.len(),
            super::PROJECTION_MAX_METADATA_ENTRIES
        );
        assert!(
            validated
                .metadata
                .values()
                .all(|v| v.len() <= super::PROJECTION_MAX_METADATA_VALUE_BYTES)
        );
    }

    #[test]
    fn projection_serde_tolerates_old_payloads_and_unknown_keys() {
        let old: crate::types::PermissionPromptDetails = serde_json::from_value(json!({})).unwrap();
        assert!(old.display.is_none());
        let with_display: crate::types::PermissionPromptDetails = serde_json::from_value(json!({
            "display": {
                "effective_command": "ls",
                "rewritten": true,
                "unknown_future_key": "ignored"
            }
        }))
        .unwrap();
        let display = with_display.display.expect("display");
        assert_eq!(display.effective_command.as_deref(), Some("ls"));
        assert!(display.rewritten);
    }

    #[test]
    fn fallback_descriptions_cover_known_tools() {
        let input = json!({"path": "/tmp/a.txt", "start": 2, "end": 4});
        let facts = extract_tool_facts(&input);
        let cases = [
            ("edit", "edit /tmp/a.txt"),
            ("multiedit", "multiedit /tmp/a.txt"),
            ("edit_lines", "edit /tmp/a.txt:2-4"),
            ("write", "write /tmp/a.txt"),
            ("read", "read /tmp/a.txt:2-4"),
        ];
        for (tool, expected) in cases {
            assert_eq!(
                fallback_description(&ToolKey::native(tool), &input, &facts).as_deref(),
                Some(expected),
                "{tool}"
            );
        }
        let web = json!({"url": "https://example.com", "format": "text"});
        let web_facts = extract_tool_facts(&web);
        assert_eq!(
            fallback_description(&ToolKey::native("webfetch"), &web, &web_facts).as_deref(),
            Some("https://example.com [text]")
        );
        let mcp = ToolKey::McpTool {
            server: "srv".into(),
            tool: "probe".into(),
        };
        assert_eq!(
            fallback_description(&mcp, &json!({}), &Default::default()).as_deref(),
            Some("srv.probe")
        );
    }

    #[test]
    fn tool_facts_normalize_paths_ranges_and_diffs() {
        let facts = extract_tool_facts(&json!({
            "path": "/tmp/a.txt",
            "old_string": "a",
            "new_string": "b",
            "start": 2,
            "end": 4,
        }));
        assert_eq!(facts.paths, ["/tmp/a.txt"]);
        assert!(facts.ranges.contains(&PromptRange {
            start: Some(2),
            end: Some(4)
        }));
        assert_eq!(facts.diffs[0].old, "a");
        assert_eq!(facts.diffs[0].new, "b");
        assert_eq!(facts.diffs[0].path.as_deref(), Some("/tmp/a.txt"));
    }

    #[test]
    fn bash_tool_gets_a_bash_analysis() {
        let (facts, bash) = super::tool_facts_and_bash(
            &ToolKey::native("bash"),
            &json!({"command": "cargo test", "description": "run tests", "workdir": "/tmp", "timeout": 30, "background": true}),
            false,
        );
        assert_eq!(facts.description.as_deref(), Some("run tests"));
        assert_eq!(facts.workdir.as_deref(), Some("/tmp"));
        assert_eq!(facts.timeout, Some(30));
        assert_eq!(facts.background, Some(true));
        let bash = bash.expect("bash tool analysis");
        assert_eq!(bash.steps, ["cargo test"]);
        assert!(!bash.complex);
    }

    #[test]
    fn build_details_projects_rules_facts_display_and_cause_without_authorizing() {
        let session = maki_storage::id::SessionRef::generate();
        let cause = crate::types::PromptCause::at_scope(
            crate::types::PromptCauseKind::ForcedOrComplexConstruct,
            "cargo test",
        )
        .with_detail("forced");
        let rule = crate::types::PromptScopeRule {
            scope: "cargo test".into(),
            rule: Some("cargo *".into()),
            matched_rule: None,
            held_rule: None,
            cause: Some(cause.clone()),
        };
        let details = super::build_details(
            &ToolKey::native("bash"),
            &json!({"command": "cargo test", "description": "run tests", "workdir": "/tmp"}),
            &["cargo test".into()],
            vec![rule],
            vec![cause.clone()],
            Some("because"),
            Some(&session),
            true,
        );
        assert_eq!(details.allow_scopes, ["cargo *"]);
        assert_eq!(details.scope_rules[0].scope, "cargo test");
        assert_eq!(details.cause.as_ref(), Some(&cause));
        assert_eq!(details.facts.description.as_deref(), Some("run tests"));
        let bash = details.bash.expect("bash analysis");
        assert_eq!(bash.steps, ["cargo test"]);
        assert!(bash.forced);
        let display = details.display.expect("display metadata");
        assert_eq!(display.description.as_deref(), Some("run tests"));
        assert_eq!(display.workdir.as_deref(), Some("/tmp"));
        assert!(display.effective_command.is_none());
        assert_eq!(details.session_id, session.as_str());
        assert!(details.reason_is_content);
    }

    #[test]
    fn ui_does_not_own_shell_parsing() {
        let manifest = include_str!("../../maki-ui/Cargo.toml");
        let component = include_str!("../../maki-ui/src/components/permission_prompt.rs");
        assert!(!manifest.contains("tree-sitter"));
        assert!(!component.contains("analyze_bash"));
        assert!(!component.contains("tree_sitter"));
    }
}
