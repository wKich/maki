use std::collections::BTreeMap;

use maki_config::ToolKey;
use maki_storage::id::SessionRef;
use serde_json::Value;
use tree_sitter::{Node, Parser};

use crate::types::{
    BashAnalysis, PermissionPromptDetails, PromptCause, PromptDiffBlock, PromptDisplay,
    PromptRange, PromptScopeRule, PromptToolFacts,
};

pub const BASH_TOOL_NAME: &str = "bash";
const MAX_FACT_TEXT_BYTES: usize = 4096;
const COMPLEX_NODE_KINDS: [&str; 4] = [
    "command_substitution",
    "process_substitution",
    "subshell",
    "arithmetic_expansion",
];
const WALK_THROUGH_KINDS: [&str; 4] = ["program", "list", "pipeline", "redirected_statement"];
const REDIRECT_KINDS: [&str; 2] = ["file_redirect", "herestring_redirect"];
const HEREDOC_KIND: &str = "heredoc_redirect";
const PIPELINE_KIND: &str = "pipeline";
const EDIT_OLD_KEYS: [&str; 2] = ["old_string", "old"];
const EDIT_NEW_KEYS: [&str; 2] = ["new_string", "new"];
const PATH_KEYS: [&str; 3] = ["path", "file_path", "filePath"];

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
    let (facts, bash) = tool_facts_and_bash(tool, input, force_prompt);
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
            |command| analyze_bash(command, forced),
        )
    });
    (facts, bash)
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
    PromptToolFacts {
        description,
        workdir,
        timeout,
        background,
        paths,
        ranges,
        diffs,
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

pub fn analyze_bash(command: &str, forced: bool) -> BashAnalysis {
    let Some(tree) = parse_bash(command) else {
        return BashAnalysis {
            steps: vec![command.trim().to_owned()],
            complex: true,
            forced,
            ..Default::default()
        };
    };
    let source = command.as_bytes();
    let root = tree.root_node();
    let mut analysis = BashAnalysis {
        complex: root.has_error(),
        forced,
        ..Default::default()
    };
    collect_analysis(root, source, &mut analysis);
    if analysis.steps.is_empty() && !command.trim().is_empty() {
        analysis.steps.push(command.trim().to_owned());
    }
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

fn collect_analysis(node: Node<'_>, source: &[u8], analysis: &mut BashAnalysis) {
    let kind = node.kind();
    if COMPLEX_NODE_KINDS.contains(&kind) {
        analysis.complex = true;
    }
    match kind {
        HEREDOC_KIND => {
            let text = node_text(node, source);
            if !text.is_empty() {
                analysis.heredocs.push(text.to_owned());
                analysis.redirects.push(text.to_owned());
            }
        }
        kind if REDIRECT_KINDS.contains(&kind) => {
            let text = node_text(node, source);
            if !text.is_empty() {
                analysis.redirects.push(text.to_owned());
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
        collect_analysis(child, source, analysis);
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

#[cfg(test)]
mod tests {
    use maki_config::ToolKey;
    use serde_json::json;

    use super::{analyze_bash, extract_tool_facts};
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
    fn bash_analysis_reports_complex_unterminated_and_forced() {
        let analysis = analyze_bash("echo $(whoami", true);
        assert!(analysis.complex);
        assert!(analysis.forced);
        assert!(analysis.steps.iter().any(|s| s.contains("echo")));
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
