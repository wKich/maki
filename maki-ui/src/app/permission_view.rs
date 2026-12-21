use std::time::{Duration, Instant};

use maki_lua::{
    PERMISSION_PROMPT_VIEW_DEADLINE, PermissionPromptBody, PermissionViewAnswer,
    PermissionViewReason,
};
use tokio::sync::oneshot::Receiver;
use tokio::sync::oneshot::error::TryRecvError;

use super::App;
use crate::components::permission_prompt::ProjectAnswers;
use crate::repaint::Dirty;

const PERMISSION_VIEW_ANSWER_WAIT: Duration =
    Duration::from_secs(PERMISSION_PROMPT_VIEW_DEADLINE.as_secs() + 2);

#[derive(Default)]
pub(crate) struct PermissionViewState {
    next_generation: u64,
    pending: Option<PendingPermissionView>,
    signature: Option<ViewSignature>,
}

impl PermissionViewState {
    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
}

struct PendingPermissionView {
    generation: u64,
    tool_id: String,
    signature: ViewSignature,
    deadline: Instant,
    rx: Receiver<Option<PermissionPromptBody>>,
}

#[derive(Clone, PartialEq, Eq)]
struct ViewSignature {
    id: String,
    request_revision: u64,
    queue_depth: usize,
    project_answers: ProjectAnswers,
    project_trusted: bool,
    layer_revision: u64,
    permission_revision: u64,
    width: u16,
    available_rows: u16,
    expanded: bool,
    theme: u64,
}

impl App {
    pub(crate) fn tick_permission_view(&mut self) -> Dirty {
        if self.permission_prompt.front_id().is_none() {
            self.permission_view.pending = None;
            self.permission_view.signature = None;
            return Dirty::NO;
        }
        if !self.lua_event_handle.permission_prompt_layered() {
            self.permission_view.pending = None;
            self.permission_view.signature = None;
            return Dirty::from(self.permission_prompt.clear_custom_body());
        }
        let project_answers =
            ProjectAnswers::new(self.permissions.project_is_trusted(), &self.trust);
        self.permission_prompt
            .refresh_project_answers(project_answers);
        let signature = self.view_signature();
        let mut dirty = self.poll_permission_view_reply(&signature);
        let reason = match &self.permission_view.signature {
            None => PermissionViewReason::Open,
            Some(prev)
                if prev.id != signature.id
                    || prev.request_revision != signature.request_revision =>
            {
                PermissionViewReason::Open
            }
            Some(prev) if prev.expanded != signature.expanded => {
                if signature.expanded {
                    PermissionViewReason::Expand
                } else {
                    PermissionViewReason::Collapse
                }
            }
            Some(prev)
                if prev.width != signature.width
                    || prev.available_rows != signature.available_rows =>
            {
                PermissionViewReason::Resize
            }
            Some(prev) if prev.theme != signature.theme => PermissionViewReason::Theme,
            Some(prev)
                if prev.queue_depth != signature.queue_depth
                    || prev.project_answers != signature.project_answers
                    || prev.project_trusted != signature.project_trusted
                    || prev.layer_revision != signature.layer_revision
                    || prev.permission_revision != signature.permission_revision =>
            {
                PermissionViewReason::Open
            }
            Some(_) => return dirty,
        };
        let generation = self.permission_view.next_generation;
        self.permission_view.next_generation = generation + 1;
        let Some(req) = self.permission_prompt.view_request(
            generation,
            signature.width,
            signature.available_rows,
            reason,
            signature.layer_revision,
            signature.permission_revision,
            signature.theme,
        ) else {
            return dirty;
        };
        match self.lua_event_handle.request_permission_prompt_view(req) {
            PermissionViewAnswer::Builtin(_) => {
                self.permission_view.pending = None;
                if self.permission_prompt.clear_custom_body() {
                    dirty |= Dirty::YES;
                }
            }
            PermissionViewAnswer::Pending(rx) => {
                self.permission_view.pending = Some(PendingPermissionView {
                    generation,
                    tool_id: signature.id.clone(),
                    signature: signature.clone(),
                    deadline: Instant::now() + PERMISSION_VIEW_ANSWER_WAIT,
                    rx,
                });
            }
        }
        self.permission_view.signature = Some(signature);
        dirty
    }

    fn view_signature(&self) -> ViewSignature {
        let (width, available_rows) = self.permission_prompt_metrics(self.terminal_area);
        let project_answers = self
            .permission_prompt
            .front_project_answers()
            .unwrap_or(ProjectAnswers::Saved);
        ViewSignature {
            id: self
                .permission_prompt
                .front_id()
                .unwrap_or_default()
                .to_owned(),
            request_revision: self.permission_prompt.front_revision().unwrap_or_default(),
            queue_depth: self.permission_prompt.queue_depth(),
            project_answers,
            project_trusted: project_answers.is_trusted(),
            layer_revision: self.lua_event_handle.layer_revision(),
            permission_revision: self
                .lua_event_handle
                .permission_revision()
                .wrapping_add(self.permissions.revision()),
            width,
            available_rows,
            expanded: self.permission_prompt.expanded(),
            theme: maki_highlight::theme_generation(),
        }
    }

    fn poll_permission_view_reply(&mut self, current: &ViewSignature) -> Dirty {
        enum Reply {
            Body(Option<PermissionPromptBody>),
            Stale,
        }
        let Some(pending) = self.permission_view.pending.as_mut() else {
            return Dirty::NO;
        };
        let answered = pending.rx.try_recv();
        let expired = Instant::now() >= pending.deadline;
        let reply = match answered {
            Ok(Some(body)) if body.generation == pending.generation => Reply::Body(Some(body)),
            Ok(Some(_)) => Reply::Stale,
            Ok(None) => Reply::Body(None),
            Err(TryRecvError::Closed) => Reply::Body(None),
            Err(TryRecvError::Empty) if expired => Reply::Body(None),
            Err(TryRecvError::Empty) => return Dirty::NO,
        };
        let pending = self
            .permission_view
            .pending
            .take()
            .expect("checked pending");
        if pending.signature != *current
            || self.permission_prompt.front_id() != Some(pending.tool_id.as_str())
        {
            return Dirty::NO;
        }
        match reply {
            Reply::Stale => Dirty::NO,
            Reply::Body(Some(body)) => {
                self.permission_prompt.set_custom_body(Some(body.lines));
                Dirty::YES
            }
            Reply::Body(None) => Dirty::from(self.permission_prompt.clear_custom_body()),
        }
    }
}
