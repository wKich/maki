use maki_agent::SnapshotLine;
use serde_json::Value;
use tokio::sync::oneshot;

pub const PERMISSION_PROMPT_VIEW_SLOT: &str = "ui.permission_prompt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionViewReason {
    Open,
    Resize,
    Expand,
    Collapse,
    Theme,
}

impl PermissionViewReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resize => "resize",
            Self::Expand => "expand",
            Self::Collapse => "collapse",
            Self::Theme => "theme",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PermissionPromptViewRequest {
    pub generation: u64,
    pub tool: String,
    pub tool_id: String,
    pub input: Value,
    pub scopes: Vec<String>,
    pub allow_scopes: Vec<String>,
    pub reason: Option<String>,
    pub subagent_id: Option<String>,
    pub task_id: Option<String>,
    pub session_id: String,
    pub queued: usize,
    pub project_answers: &'static str,
    pub project_trusted: bool,
    pub width: u16,
    pub available_rows: u16,
    pub expanded: bool,
    pub layout_reason: PermissionViewReason,
    pub builtin_body: Vec<SnapshotLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PermissionPromptBody {
    pub generation: u64,
    pub lines: Vec<SnapshotLine>,
}

#[derive(Debug)]
pub enum PermissionViewAnswer {
    Builtin(PermissionPromptBody),
    Pending(oneshot::Receiver<Option<PermissionPromptBody>>),
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use maki_agent::SnapshotLine;
    use maki_agent::tools::ToolRegistry;
    use serde_json::json;

    use super::{
        PERMISSION_PROMPT_VIEW_SLOT, PermissionPromptBody, PermissionPromptViewRequest,
        PermissionViewAnswer, PermissionViewReason,
    };
    use crate::api::util::command::UiAction;
    use crate::loader::PluginHost;
    use crate::plugin_permissions::PluginPermissions;
    use crate::test_support::wait_reply;

    const PLUGIN: &str = "view";
    const WAIT: Duration = Duration::from_secs(5);
    const GENERATION: u64 = 7;
    const BUILTIN_LINE: &str = "builtin body";

    fn request(generation: u64) -> PermissionPromptViewRequest {
        PermissionPromptViewRequest {
            generation,
            tool: "bash".into(),
            tool_id: "call-1".into(),
            input: json!({ "command": "echo hi" }),
            scopes: vec!["echo hi".into()],
            allow_scopes: vec!["echo *".into()],
            reason: Some("escalated".into()),
            subagent_id: Some("sub-1".into()),
            task_id: Some("task-1".into()),
            session_id: "session-1".into(),
            queued: 2,
            project_answers: "saved",
            project_trusted: true,
            width: 60,
            available_rows: 5,
            expanded: true,
            layout_reason: PermissionViewReason::Expand,
            builtin_body: vec![SnapshotLine::plain(BUILTIN_LINE.into())],
        }
    }

    fn line_text(line: &SnapshotLine) -> String {
        line.spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn body_text(body: &PermissionPromptBody) -> String {
        body.lines
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn ask(host: &PluginHost) -> Option<PermissionPromptBody> {
        match host.event_handle().request_permission_prompt_view(request(GENERATION)) {
            PermissionViewAnswer::Pending(rx) => wait_reply(rx, WAIT).flatten(),
            PermissionViewAnswer::Builtin(_) => panic!("a layer is loaded"),
        }
    }

    fn load(host: &PluginHost, permissions: PluginPermissions, source: &str) {
        host.load_source_with_permissions(PLUGIN, source, permissions)
            .unwrap();
    }

    #[test]
    fn a_layer_replaces_the_body_and_sees_request_and_layout() {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        load(
            &host,
            PluginPermissions::trusted(),
            r#"
            maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                local b = maki.ui.buf({ scratch = true })
                b:line(string.format("%s|%s|%d|%d|%s|%s",
                    req.tool, req.tool_id, ctx.width, ctx.available_rows,
                    ctx.expanded and "expanded" or "collapsed", ctx.reason))
                b:line(req.scopes[1])
                b:line(req.allow_scopes[1])
                b:line(req.input.command)
                return { body = b }
            end)
            "#,
        );

        let body = ask(&host).expect("a custom body");
        assert_eq!(body.generation, GENERATION);
        assert_eq!(
            body_text(&body),
            "bash|call-1|60|5|expanded|expand\necho hi\necho *\necho hi"
        );
    }

    #[test_case::test_case("return nil" ; "nil")]
    #[test_case::test_case("return 42" ; "invalid")]
    #[test_case::test_case("error('boom')" ; "throws")]
    fn broken_layer_results_fall_back_to_the_builtin_body(answer: &str) {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        load(
            &host,
            PluginPermissions::trusted(),
            &format!(
                r#"
                maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                    {answer}
                end)
                "#
            ),
        );
        assert!(ask(&host).is_none());
    }

    #[test]
    fn prev_returns_the_builtin_body_and_can_be_modified() {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        load(
            &host,
            PluginPermissions::trusted(),
            r#"
            maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                local b = prev(req, ctx)
                b:line("added by layer")
                return b
            end)
            "#,
        );
        let body = ask(&host).expect("prev's body");
        assert_eq!(body_text(&body), format!("{BUILTIN_LINE}\nadded by layer"));
    }

    #[test]
    fn awaiting_in_the_view_falls_back_to_the_builtin_body() {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        load(
            &host,
            PluginPermissions::trusted(),
            r#"
            maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                maki.async.sleep(0)
                local b = maki.ui.buf({ scratch = true })
                b:line("never")
                return b
            end)
            "#,
        );
        assert!(ask(&host).is_none());
    }

    #[test]
    fn a_layer_without_session_read_gets_redacted_content_and_warns_once() {
        let mut host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        let mut ui = host.take_ui_action_rx().unwrap();
        load(
            &host,
            PluginPermissions::denied(),
            r#"
            maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                local b = maki.ui.buf({ scratch = true })
                b:line(string.format("%s|%s|%s|%s|%s|%s|%d|%s",
                    tostring(req.redacted), tostring(req.input), tostring(req.scopes),
                    req.tool, req.session_id, req.project_answers, req.queued,
                    tostring(req.reason)))
                return b
            end)
            "#,
        );

        let first = ask(&host).expect("redacted body");
        let second = ask(&host).expect("redacted body");
        assert_eq!(body_text(&first), "true|nil|nil|bash|session-1|saved|2|escalated");
        assert_eq!(body_text(&second), body_text(&first));

        let mut flashes = 0;
        while let Ok(action) = ui.try_recv() {
            if let UiAction::Flash(msg) = action {
                assert!(msg.contains(PERMISSION_PROMPT_VIEW_SLOT), "{msg}");
                flashes += 1;
            }
        }
        assert_eq!(flashes, 1, "warn once per plugin");
    }

    #[test]
    fn a_layer_with_session_read_sees_request_content() {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        load(
            &host,
            PluginPermissions::from_approved(["session_read"]),
            r#"
            maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                local b = maki.ui.buf({ scratch = true })
                b:line(string.format("%s|%s|%s|%s|%s|%s|%s",
                    tostring(req.redacted), req.input.command, req.scopes[1],
                    req.allow_scopes[1], req.subagent_id, req.task_id,
                    tostring(req.project_trusted)))
                return b
            end)
            "#,
        );
        let body = ask(&host).expect("content body");
        assert_eq!(
            body_text(&body),
            "false|echo hi|echo hi|echo *|sub-1|task-1|true"
        );
    }

    #[test]
    fn no_layers_answers_with_the_builtin_snapshot() {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        let answer = host
            .event_handle()
            .request_permission_prompt_view(request(GENERATION));
        match answer {
            PermissionViewAnswer::Builtin(body) => {
                assert_eq!(body.generation, GENERATION);
                assert_eq!(body_text(&body), BUILTIN_LINE);
            }
            PermissionViewAnswer::Pending(_) => panic!("no layer should skip Lua"),
        }
    }

    #[test]
    fn a_busy_layer_passes_the_deadline_and_falls_back() {
        let host = PluginHost::new(Arc::new(ToolRegistry::new())).unwrap();
        load(
            &host,
            PluginPermissions::trusted(),
            r#"
            maki.api.set_slot("ui.permission_prompt", function(prev, req, ctx)
                while true do end
            end)
            "#,
        );
        let start = std::time::Instant::now();
        assert!(ask(&host).is_none());
        assert!(
            start.elapsed() < WAIT,
            "the deadline must end a spinning layer"
        );
    }
}
