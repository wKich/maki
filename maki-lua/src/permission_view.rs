use maki_agent::{
    BashAnalysis, PermissionPromptDetails, PromptCause, PromptDisplay, PromptHighlight,
    PromptPreview, PromptScopeRule, PromptToolFacts, SnapshotLine,
};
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
    pub scope_rules: Vec<PromptScopeRule>,
    pub facts: PromptToolFacts,
    pub bash: Option<BashAnalysis>,
    pub cause: Option<PromptCause>,
    pub causes: Vec<PromptCause>,
    pub display: Option<PromptDisplay>,
    pub preview: Option<PromptPreview>,
    pub highlight: Option<PromptHighlight>,
    pub reason_is_content: bool,
    pub request_revision: u64,
    pub layer_revision: u64,
    pub permission_revision: u64,
    pub width: u16,
    pub available_rows: u16,
    pub expanded: bool,
    pub layout_reason: PermissionViewReason,
    pub theme_generation: u64,
    pub builtin_body: Vec<SnapshotLine>,
}

impl PermissionPromptViewRequest {
    #[allow(clippy::too_many_arguments)]
    pub fn from_details(
        generation: u64,
        details: PermissionPromptDetails,
        tool: String,
        tool_id: String,
        input: Value,
        scopes: Vec<String>,
        reason: Option<String>,
        width: u16,
        available_rows: u16,
        expanded: bool,
        layout_reason: PermissionViewReason,
        theme_generation: u64,
        builtin_body: Vec<SnapshotLine>,
    ) -> Self {
        Self {
            generation,
            tool,
            tool_id,
            input,
            scopes,
            allow_scopes: details.allow_scopes,
            reason,
            subagent_id: details.subagent_id,
            task_id: details.task_id,
            session_id: details.session_id,
            queued: details.queue_depth,
            project_answers: "",
            project_trusted: details.project_trusted,
            scope_rules: details.scope_rules,
            facts: details.facts,
            bash: details.bash,
            cause: details.cause,
            causes: details.causes,
            display: details.display,
            preview: details.preview,
            highlight: details.highlight,
            reason_is_content: details.reason_is_content,
            request_revision: details.request_revision,
            layer_revision: 0,
            permission_revision: 0,
            width,
            available_rows,
            expanded,
            layout_reason,
            theme_generation,
            builtin_body,
        }
    }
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
