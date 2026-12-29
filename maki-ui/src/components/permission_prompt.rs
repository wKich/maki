use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::components::permission_body::{self, BodyOutput};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use maki_agent::permissions::{DEFAULT_DENY_GUIDANCE, PermissionAnswer, generalized_scopes};
use maki_agent::{
    PermissionPromptDetails, PermissionPromptModel, PromptHighlight, PromptScopeRule, SnapshotLine,
};
use maki_config::ToolKey;
use maki_config::project::TrustState;
use maki_lua::{PermissionPromptViewRequest, PermissionViewReason};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use serde_json::Value;

use crate::components::form::{FORM_WRAP, form_block};
use crate::components::hint_line;
use crate::components::is_ctrl;
use crate::components::tool_display::resolve_span_style;
use crate::components::{Caret, Overlay, field_line, painted_caret};
use crate::text_buffer::TextBuffer;
use crate::theme;

const TITLE: &str = " Permission Required ";
const COLLAPSED_BODY_ROWS: u16 = 6;
const INDICATOR_PREFIX: &str = "  ";
const HINT_ALLOW_ROW: &[(&str, &str)] = &[
    ("y", "Allow"),
    ("a", "Always (project)"),
    ("A", "Always (all projects)"),
    ("s", "Session"),
];
const HINT_DENY_ROW: &[(&str, &str)] = &[
    ("n", "Deny"),
    ("d", "Deny-always (project)"),
    ("D", "Deny-always (all)"),
];

// An untrusted folder keeps its project answers in memory, so the rows say
// what the answer really does instead of promising a saved rule.
const HINT_ALLOW_ROW_UNTRUSTED: &[(&str, &str)] = &[
    ("y", "Allow"),
    ("a", "Project (this session)"),
    ("A", "Always (all projects, saved)"),
    ("s", "Session"),
];
const HINT_DENY_ROW_UNTRUSTED: &[(&str, &str)] = &[
    ("n", "Deny"),
    ("d", "Deny project (this session)"),
    ("D", "Deny-always (all, saved)"),
];
const HINT_SCROLL_ROW: &[(&str, &str)] = &[("j/k", "Scroll"), ("PgUp/PgDn", "Page")];
const HINT_EXPAND_ROW: &[(&str, &str)] = &[("e", "Expand")];
const HINT_COLLAPSE_ROW: &[(&str, &str)] = &[("e", "Collapse")];
const UNTRUSTED_NOTICE: &str = "folder not trusted, project answers last for this session only";
/// Nothing is written into a folder the user declined, so the answer that
/// survives a restart is the global one and the prompt has to name it.
const UNTRUSTED_DURABLE_ANSWER: &str = "use D to save a deny that outlives this session";
const TRUST_TO_SAVE_NOTICE: &str =
    "/trust saves later project answers here, this folder has no .maki files to load";

const CONFIRM_ALLOW_PROJECT_HINTS: &[(&str, &str)] = &[
    ("Enter / y", "Confirm allow-always (project)"),
    ("any", "Cancel"),
];
const CONFIRM_ALLOW_ALL_HINTS: &[(&str, &str)] = &[
    ("Enter / y", "Confirm allow-always (all projects)"),
    ("any", "Cancel"),
];
const CONFIRM_SESSION_HINTS: &[(&str, &str)] =
    &[("Enter / y", "Confirm allow (session)"), ("any", "Cancel")];
const CONFIRM_DENY_PROJECT_HINTS: &[(&str, &str)] = &[
    ("Enter / y", "Confirm deny-always (project)"),
    ("any", "Cancel"),
];
const CONFIRM_DENY_ALL_HINTS: &[(&str, &str)] = &[
    ("Enter / y", "Confirm deny-always (all projects)"),
    ("any", "Cancel"),
];
const CONFIRM_ALLOW_PROJECT_SESSION_HINTS: &[(&str, &str)] = &[
    ("Enter / y", "Confirm allow (project, this session)"),
    ("any", "Cancel"),
];
const CONFIRM_DENY_PROJECT_SESSION_HINTS: &[(&str, &str)] = &[
    ("Enter / y", "Confirm deny (project, this session)"),
    ("any", "Cancel"),
];

const DENY_GUIDANCE_HINTS: &[(&str, &str)] = &[("Enter", "Deny"), ("Esc", "Cancel")];
const QUEUED_NOTICE: &str = "more request(s) waiting";

fn aligned_hint_rows(rows: &[&[(&str, &str)]]) -> Vec<Line<'static>> {
    let t = theme::current();
    let max_cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let mut col_widths = vec![0usize; max_cols];
    for row in rows {
        for (i, (key, desc)) in row.iter().enumerate() {
            let cell_len = key.len() + 1 + desc.len();
            col_widths[i] = col_widths[i].max(cell_len);
        }
    }
    rows.iter()
        .map(|row| {
            let mut spans = Vec::with_capacity(row.len() * 2);
            for (i, (key, desc)) in row.iter().enumerate() {
                spans.push(Span::styled(format!("  {key}"), t.keybind_key));
                let cell_len = key.len() + 1 + desc.len();
                let pad = if i + 1 < row.len() {
                    col_widths[i].saturating_sub(cell_len)
                } else {
                    0
                };
                spans.push(Span::styled(
                    format!(" {desc}{:width$}", "", width = pad),
                    t.tool_dim,
                ));
            }
            Line::from(spans)
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PromptState {
    #[default]
    Normal,
    ConfirmAllowAlwaysProject,
    ConfirmAllowAlwaysGlobal,
    ConfirmAllowSession,
    ConfirmDenyAlwaysProject,
    ConfirmDenyAlwaysGlobal,
    DenyEditing,
}

/// Where a project answer lands, which decides what the rows promise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectAnswers {
    Saved,
    /// Untrusted, and `/trust` would load nothing. Only here may the prompt
    /// suggest it, because anywhere else that yes runs the repository's code.
    SessionUntilTrusted,
    SessionOnly,
}

impl ProjectAnswers {
    pub fn new(project_trusted: bool, trust: &TrustState) -> Self {
        match (project_trusted, trust) {
            (true, _) => Self::Saved,
            (false, TrustState::Vacant(_)) => Self::SessionUntilTrusted,
            (false, _) => Self::SessionOnly,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::SessionUntilTrusted => "session_until_trusted",
            Self::SessionOnly => "session_only",
        }
    }

    pub fn is_trusted(self) -> bool {
        matches!(self, Self::Saved)
    }
}

struct Request {
    model: PermissionPromptModel,
    project_answers: ProjectAnswers,
}

impl Request {
    fn id(&self) -> &str {
        &self.model.id
    }

    fn subagent_id(&self) -> Option<&str> {
        self.model.details.subagent_id.as_deref()
    }

    fn details(&self) -> &PermissionPromptDetails {
        &self.model.details
    }
}

/// An answer carries the ask it settles: the agent only accepts one naming the
/// request it is parked on, and the ask on screen is not always the last one in.
#[derive(Debug)]
pub struct AnsweredRequest {
    pub id: String,
    pub subagent_id: Option<String>,
    pub answer: PermissionAnswer,
}

/// Where the deny field's caret sits in the prompt's lines, before wrapping.
struct FieldCaret {
    row: usize,
    caret: Caret,
}

struct PromptMetrics {
    inner_width: u16,
    top: Vec<Line<'static>>,
    body: Vec<Line<'static>>,
    bottom: Vec<Line<'static>>,
    field: Option<FieldCaret>,
    top_rows: u16,
    bottom_rows: u16,
    body_rows: u16,
    viewport: u16,
    overflow: bool,
    height: u16,
}

/// Every request parks a tool call until it is answered, so asks that arrive
/// while one is on screen queue up behind it instead of replacing it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BodyCacheKey {
    revision: u64,
    width: u16,
    expanded: bool,
    theme_generation: u64,
}

struct BodyCache {
    key: BodyCacheKey,
    output: Rc<BodyOutput>,
    builds: u64,
}

pub struct PermissionPrompt {
    /// The front is the one on screen; `state` and `buffer` belong to it and
    /// reset whenever it leaves.
    queue: VecDeque<Request>,
    state: PromptState,
    buffer: TextBuffer,
    expanded: bool,
    scroll: u16,
    viewport_rows: u16,
    custom_body: Option<Vec<SnapshotLine>>,
    next_revision: u64,
    body_cache: RefCell<Option<BodyCache>>,
}

impl Overlay for PermissionPrompt {
    fn is_prompting(&self) -> bool {
        self.is_open()
    }

    fn is_open(&self) -> bool {
        !self.queue.is_empty()
    }

    fn is_modal(&self) -> bool {
        false
    }

    /// Only reached by a cancel or a session reset, and the prompt takes every
    /// key while it holds an ask, so neither runs over one: an ask from a task
    /// that outlives them would wait on an answer that never comes.
    fn close(&mut self) {
        self.queue.clear();
        self.reset_entry();
    }
}

impl PermissionPrompt {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            state: PromptState::Normal,
            buffer: TextBuffer::new(String::new()),
            expanded: false,
            scroll: 0,
            viewport_rows: COLLAPSED_BODY_ROWS,
            custom_body: None,
            next_revision: 0,
            body_cache: RefCell::new(None),
        }
    }

    #[allow(dead_code)]
    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        id: String,
        tool: ToolKey,
        input: Value,
        scopes: Vec<String>,
        subagent_id: Option<String>,
        task_id: Option<String>,
        session_id: String,
        project_answers: ProjectAnswers,
        reason: Option<String>,
    ) {
        let details = PermissionPromptDetails {
            session_id,
            task_id,
            subagent_id,
            project_answers: Some(project_answers.as_str().to_owned()),
            project_trusted: project_answers.is_trusted(),
            reason_is_content: reason.is_some(),
            ..Default::default()
        };
        let model = PermissionPromptModel::new(id, tool, input, scopes, reason, details);
        self.push_model(model, project_answers);
    }

    pub fn push_model(
        &mut self,
        mut model: PermissionPromptModel,
        project_answers: ProjectAnswers,
    ) {
        self.fill_model_details(&mut model);
        let revision = self.next_revision;
        self.next_revision = revision + 1;
        model.details.request_revision = revision;
        model.details.project_answers = Some(project_answers.as_str().to_owned());
        model.details.project_trusted = project_answers.is_trusted();
        model.details.queue_depth = self.queue.len();
        if self.queue.is_empty() {
            self.reset_entry();
        }
        self.queue.push_back(Request {
            model,
            project_answers,
        });
    }

    fn fill_model_details(&self, model: &mut PermissionPromptModel) {
        let allow = generalized_scopes(&model.tool, &model.scopes);
        if model.details.allow_scopes.is_empty() {
            model.details.allow_scopes = if allow == model.scopes {
                vec![]
            } else {
                allow.clone()
            };
        }
        if model.details.scope_rules.is_empty() && !model.scopes.is_empty() {
            model.details.scope_rules = model
                .scopes
                .iter()
                .enumerate()
                .map(|(i, scope)| PromptScopeRule {
                    scope: scope.clone(),
                    rule: allow.get(i).filter(|rule| *rule != scope).cloned(),
                    ..Default::default()
                })
                .collect();
        }
    }

    fn reset_entry(&mut self) {
        self.state = PromptState::Normal;
        self.buffer = TextBuffer::new(String::new());
        self.expanded = false;
        self.scroll = 0;
        self.viewport_rows = COLLAPSED_BODY_ROWS;
        self.custom_body = None;
    }

    /// A cancelled subagent has nothing left to answer with, so its asks leave
    /// with it instead of parking the panel on a dead tool call.
    pub fn drop_subagent(&mut self, subagent_id: &str) {
        let owns = |request: &Request| request.subagent_id() == Some(subagent_id);
        if self.queue.front().is_some_and(owns) {
            self.reset_entry();
        }
        self.queue.retain(|request| !owns(request));
    }

    pub(crate) fn is_asking(&self, id: &str) -> bool {
        self.queue.iter().any(|request| request.id() == id)
    }

    pub(crate) fn tool(&self) -> Option<&ToolKey> {
        self.queue.front().map(|request| &request.model.tool)
    }

    pub fn front_id(&self) -> Option<&str> {
        self.queue.front().map(Request::id)
    }

    pub fn front_revision(&self) -> Option<u64> {
        self.queue
            .front()
            .map(|request| request.details().request_revision)
    }

    pub fn front_project_answers(&self) -> Option<ProjectAnswers> {
        self.queue.front().map(|request| request.project_answers)
    }

    pub fn refresh_project_answers(&mut self, project_answers: ProjectAnswers) -> bool {
        let Some(request) = self.queue.front_mut() else {
            return false;
        };
        if request.project_answers == project_answers {
            return false;
        }
        request.project_answers = project_answers;
        request.model.details.project_answers = Some(project_answers.as_str().to_owned());
        request.model.details.project_trusted = project_answers.is_trusted();
        true
    }

    pub fn queue_depth(&self) -> usize {
        self.queue.len().saturating_sub(1)
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn set_custom_body(&mut self, body: Option<Vec<SnapshotLine>>) {
        self.custom_body = body;
    }

    pub fn clear_custom_body(&mut self) -> bool {
        self.custom_body.take().is_some()
    }

    pub fn available_rows(&self, width: u16, max_panel_height: u16) -> u16 {
        let Some(request) = self.queue.front() else {
            return 0;
        };
        let inner_width = width.saturating_sub(2);
        let top_rows = wrapped_rows(&self.build_top_chrome(request), inner_width);
        let (bottom, _) = self.build_bottom_chrome(request, true, true);
        let bottom_rows = wrapped_rows(&bottom, inner_width);
        let inner_height = max_panel_height.saturating_sub(2);
        let space = inner_height.saturating_sub(top_rows.saturating_add(bottom_rows));
        let cap = if self.expanded {
            u16::MAX
        } else {
            COLLAPSED_BODY_ROWS
        };
        cap.min(space.saturating_sub(1))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn view_request(
        &self,
        generation: u64,
        width: u16,
        available_rows: u16,
        layout_reason: PermissionViewReason,
        layer_revision: u64,
        permission_revision: u64,
        theme_generation: u64,
    ) -> Option<PermissionPromptViewRequest> {
        let request = self.queue.front()?;
        let details = request.details();
        let body_output = self.cached_body(request, width, self.expanded, theme_generation);
        let builtin_body = body_output.lines.clone();
        let highlighted = body_output.highlighted;
        Some(PermissionPromptViewRequest {
            generation,
            tool: request.model.tool.to_string(),
            tool_id: request.model.id.clone(),
            input: request.model.input.clone(),
            scopes: request.model.scopes.clone(),
            allow_scopes: details.allow_scopes.clone(),
            reason: request.model.reason.clone(),
            subagent_id: details.subagent_id.clone(),
            task_id: details.task_id.clone(),
            session_id: details.session_id.clone(),
            queued: self.queue_depth(),
            project_answers: request.project_answers.as_str(),
            project_trusted: request.project_answers.is_trusted(),
            scope_rules: details.scope_rules.clone(),
            facts: details.facts.clone(),
            bash: details.bash.clone(),
            cause: details.cause.clone(),
            causes: details.causes.clone(),
            display: details.display.clone(),
            preview: details.preview.clone(),
            highlight: highlighted.then(|| PromptHighlight {
                theme_generation,
                lines: builtin_body.clone(),
            }),
            reason_is_content: details.reason_is_content,
            request_revision: details.request_revision,
            layer_revision,
            permission_revision,
            width,
            available_rows,
            expanded: self.expanded,
            layout_reason,
            theme_generation,
            builtin_body,
        })
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<AnsweredRequest> {
        let answer = self.key_answer(key)?;
        let request = self.queue.pop_front()?;
        self.reset_entry();
        Some(AnsweredRequest {
            id: request.model.id,
            subagent_id: request.model.details.subagent_id,
            answer,
        })
    }

    fn key_answer(&mut self, key: KeyEvent) -> Option<PermissionAnswer> {
        if !self.is_open() {
            return None;
        }
        let (state, buffer) = (&mut self.state, &mut self.buffer);
        if is_ctrl(&key) && key.code == KeyCode::Char('c') {
            return Some(PermissionAnswer::Deny);
        }
        if *state == PromptState::DenyEditing {
            return match key.code {
                KeyCode::Enter => {
                    let text = buffer.value().trim().to_string();
                    if text.is_empty() {
                        Some(PermissionAnswer::Deny)
                    } else {
                        Some(PermissionAnswer::DenyWithGuidance(text))
                    }
                }
                KeyCode::Esc => {
                    *buffer = TextBuffer::new(String::new());
                    *state = PromptState::Normal;
                    None
                }
                _ => {
                    buffer.handle_key(key);
                    None
                }
            };
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        let confirm_answer = match *state {
            PromptState::ConfirmAllowAlwaysProject => Some(PermissionAnswer::AllowAlwaysProject),
            PromptState::ConfirmAllowAlwaysGlobal => Some(PermissionAnswer::AllowAlwaysGlobal),
            PromptState::ConfirmAllowSession => Some(PermissionAnswer::AllowSession),
            PromptState::ConfirmDenyAlwaysProject => Some(PermissionAnswer::DenyAlwaysProject),
            PromptState::ConfirmDenyAlwaysGlobal => Some(PermissionAnswer::DenyAlwaysGlobal),
            _ => None,
        };
        if let Some(answer) = confirm_answer {
            return match key.code {
                KeyCode::Char('y') | KeyCode::Enter => Some(answer),
                _ => {
                    *state = PromptState::Normal;
                    None
                }
            };
        }
        match key.code {
            KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1);
                None
            }
            KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                None
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(self.viewport_rows.max(1));
                None
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(self.viewport_rows.max(1));
                None
            }
            KeyCode::Home => {
                self.scroll = 0;
                None
            }
            KeyCode::End => {
                self.scroll = u16::MAX;
                None
            }
            KeyCode::Char('e') => {
                self.expanded = !self.expanded;
                None
            }
            KeyCode::Char('y') => Some(PermissionAnswer::AllowOnce),
            KeyCode::Char('n') => {
                *state = PromptState::DenyEditing;
                None
            }
            KeyCode::Char('a') => {
                *state = PromptState::ConfirmAllowAlwaysProject;
                None
            }
            KeyCode::Char('A') => {
                *state = PromptState::ConfirmAllowAlwaysGlobal;
                None
            }
            KeyCode::Char('d') => {
                *state = PromptState::ConfirmDenyAlwaysProject;
                None
            }
            KeyCode::Char('D') => {
                *state = PromptState::ConfirmDenyAlwaysGlobal;
                None
            }
            KeyCode::Char('s') => {
                *state = PromptState::ConfirmAllowSession;
                None
            }
            _ => None,
        }
    }

    /// Only the deny editor has a place for {text}, anywhere else it is
    /// dropped.
    pub fn handle_paste(&mut self, text: &str) {
        if self.state == PromptState::DenyEditing {
            self.buffer.insert_text(text);
        }
    }

    fn cached_body(
        &self,
        request: &Request,
        width: u16,
        expanded: bool,
        theme_generation: u64,
    ) -> Rc<BodyOutput> {
        let key = BodyCacheKey {
            revision: request.details().request_revision,
            width,
            expanded,
            theme_generation,
        };
        let cached = self
            .body_cache
            .borrow()
            .as_ref()
            .filter(|cache| cache.key == key)
            .map(|cache| Rc::clone(&cache.output));
        if let Some(output) = cached {
            return output;
        }
        let output = Rc::new(permission_body::build_body(
            &request.model,
            expanded,
            width,
            theme_generation,
        ));
        let builds = self
            .body_cache
            .borrow()
            .as_ref()
            .map_or(0, |cache| cache.builds)
            + 1;
        *self.body_cache.borrow_mut() = Some(BodyCache {
            key,
            output: Rc::clone(&output),
            builds,
        });
        output
    }

    fn body_snapshot(&self, request: &Request, width: u16) -> Vec<SnapshotLine> {
        self.custom_body.clone().unwrap_or_else(|| {
            self.cached_body(
                request,
                width,
                self.expanded,
                maki_highlight::theme_generation(),
            )
            .lines
            .clone()
        })
    }

    fn build_top_chrome(&self, request: &Request) -> Vec<Line<'static>> {
        let t = theme::current();
        let label_style = t.tool_dim;
        let value_style = Style::new().fg(t.foreground);

        let mut tool_spans = vec![Span::raw("  "), Span::styled("tool  ", label_style)];
        if request.subagent_id().is_some() {
            tool_spans.push(Span::styled("[subtask] ", t.item_desc));
        }
        tool_spans.push(Span::styled(request.model.tool.to_string(), value_style));

        let mut lines = vec![Line::raw(""), Line::from(tool_spans)];
        if let Some(reason) = &request.model.reason {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled("why   ", label_style),
                Span::styled(reason.clone(), value_style),
            ]));
        }
        let waiting = self.queue.len() - 1;
        if waiting > 0 {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled("queue ", label_style),
                Span::styled(format!("{waiting} {QUEUED_NOTICE}"), t.item_desc),
            ]));
        }
        lines
    }

    fn build_bottom_chrome(
        &self,
        request: &Request,
        show_toggle: bool,
        scroll_hint: bool,
    ) -> (Vec<Line<'static>>, Option<FieldCaret>) {
        let t = theme::current();
        let label_style = t.tool_dim;
        let (state, buffer) = (&self.state, &self.buffer);
        let mut lines = Vec::new();
        let mut field = None;
        if *state == PromptState::DenyEditing {
            let (text, cursor_byte, tail_style) = if buffer.value().is_empty() {
                (DEFAULT_DENY_GUIDANCE, 0, t.input_placeholder)
            } else {
                (buffer.value(), buffer.cursor_byte(), Style::default())
            };
            let prefix = vec![Span::raw("  "), Span::styled("guide ", label_style)];
            let (line, caret) =
                field_line(prefix, text, cursor_byte, tail_style.reversed(), tail_style);
            field = Some(FieldCaret {
                row: lines.len(),
                caret,
            });
            lines.push(line);
        }

        let saved = request.project_answers.is_trusted();
        let notices: &[&'static str] = match request.project_answers {
            ProjectAnswers::Saved => &[],
            ProjectAnswers::SessionUntilTrusted => &[UNTRUSTED_NOTICE, TRUST_TO_SAVE_NOTICE],
            ProjectAnswers::SessionOnly => &[UNTRUSTED_NOTICE, UNTRUSTED_DURABLE_ANSWER],
        };
        for &notice in notices {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(notice, t.tool_dim),
            ]));
        }

        lines.push(Line::raw(""));
        match *state {
            PromptState::ConfirmAllowAlwaysProject => {
                lines.push(hint_line(if saved {
                    CONFIRM_ALLOW_PROJECT_HINTS
                } else {
                    CONFIRM_ALLOW_PROJECT_SESSION_HINTS
                }));
            }
            PromptState::ConfirmAllowAlwaysGlobal => {
                lines.push(hint_line(CONFIRM_ALLOW_ALL_HINTS));
            }
            PromptState::ConfirmAllowSession => {
                lines.push(hint_line(CONFIRM_SESSION_HINTS));
            }
            PromptState::ConfirmDenyAlwaysProject => {
                lines.push(hint_line(if saved {
                    CONFIRM_DENY_PROJECT_HINTS
                } else {
                    CONFIRM_DENY_PROJECT_SESSION_HINTS
                }));
            }
            PromptState::ConfirmDenyAlwaysGlobal => {
                lines.push(hint_line(CONFIRM_DENY_ALL_HINTS));
            }
            PromptState::DenyEditing => {
                lines.push(hint_line(DENY_GUIDANCE_HINTS));
            }
            PromptState::Normal => {
                let mut rows: Vec<&[(&str, &str)]> = Vec::new();
                if saved {
                    rows.push(HINT_ALLOW_ROW);
                    rows.push(HINT_DENY_ROW);
                } else {
                    rows.push(HINT_ALLOW_ROW_UNTRUSTED);
                    rows.push(HINT_DENY_ROW_UNTRUSTED);
                }
                if scroll_hint {
                    rows.push(HINT_SCROLL_ROW);
                }
                if show_toggle {
                    rows.push(if self.expanded {
                        HINT_COLLAPSE_ROW
                    } else {
                        HINT_EXPAND_ROW
                    });
                }
                lines.extend(aligned_hint_rows(&rows));
            }
        }
        lines.push(Line::raw(""));
        (lines, field)
    }

    fn metrics(&self, width: u16, max_panel_height: u16) -> Option<PromptMetrics> {
        let request = self.queue.front()?;
        let inner_width = width.saturating_sub(2);
        let top = self.build_top_chrome(request);
        let body_lines: Vec<Line<'static>> = self
            .body_snapshot(request, inner_width)
            .iter()
            .map(snapshot_line_to_line)
            .collect();
        let body_rows = wrapped_rows(&body_lines, inner_width);
        let top_rows = wrapped_rows(&top, inner_width);
        let show_toggle = self.expanded || body_rows > COLLAPSED_BODY_ROWS;
        let inner_height = max_panel_height.saturating_sub(2);
        let (mut bottom, mut field) = self.build_bottom_chrome(request, show_toggle, false);
        let mut bottom_rows = wrapped_rows(&bottom, inner_width);
        let (mut viewport, mut overflow) = compute_viewport(
            inner_height,
            top_rows,
            bottom_rows,
            body_rows,
            self.expanded,
        );
        if overflow {
            let rebuilt = self.build_bottom_chrome(request, show_toggle, true);
            bottom = rebuilt.0;
            field = rebuilt.1;
            bottom_rows = wrapped_rows(&bottom, inner_width);
            (viewport, overflow) = compute_viewport(
                inner_height,
                top_rows,
                bottom_rows,
                body_rows,
                self.expanded,
            );
        }
        let used_inner = top_rows
            .saturating_add(viewport)
            .saturating_add(bottom_rows)
            .saturating_add(u16::from(overflow));
        let height = used_inner.saturating_add(2).min(max_panel_height);
        Some(PromptMetrics {
            inner_width,
            top,
            body: body_lines,
            bottom,
            field,
            top_rows,
            bottom_rows,
            body_rows,
            viewport,
            overflow,
            height,
        })
    }

    pub fn view(&mut self, frame: &mut Frame, area: Rect) -> Option<Position> {
        if !self.is_open() {
            return None;
        }
        let metrics = self.metrics(area.width, area.height)?;
        self.viewport_rows = metrics.viewport.max(1);
        self.scroll = self
            .scroll
            .min(metrics.body_rows.saturating_sub(metrics.viewport));
        let t = theme::current();
        let block = form_block(&t, TITLE);
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let mut y = inner.y;
        let bottom_limit = inner.y.saturating_add(inner.height);
        if metrics.top_rows > 0 {
            let height = metrics.top_rows.min(inner.height);
            let area = Rect::new(inner.x, y, inner.width, height);
            frame.render_widget(
                Paragraph::new(metrics.top.clone())
                    .style(Style::new().fg(t.foreground))
                    .wrap(FORM_WRAP),
                area,
            );
            y = y.saturating_add(height);
        }
        let body_rows = metrics.viewport.min(bottom_limit.saturating_sub(y));
        if body_rows > 0 {
            let area = Rect::new(inner.x, y, inner.width, body_rows);
            frame.render_widget(
                Paragraph::new(metrics.body.clone())
                    .style(Style::new().fg(t.foreground))
                    .wrap(FORM_WRAP)
                    .scroll((self.scroll, 0)),
                area,
            );
            y = y.saturating_add(body_rows);
        }
        if metrics.overflow && y < bottom_limit {
            let text = if metrics.viewport == 0 {
                format!("{INDICATOR_PREFIX}{} body lines hidden", metrics.body_rows)
            } else {
                let first = self.scroll.saturating_add(1);
                let last = self.scroll.saturating_add(metrics.viewport);
                format!(
                    "{INDICATOR_PREFIX}lines {first}-{last} of {}",
                    metrics.body_rows
                )
            };
            let area = Rect::new(inner.x, y, inner.width, 1);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(text, t.tool_dim))),
                area,
            );
            y = y.saturating_add(1);
        }
        let bottom_rows = metrics.bottom_rows.min(bottom_limit.saturating_sub(y));
        if bottom_rows > 0 {
            let area = Rect::new(inner.x, y, inner.width, bottom_rows);
            frame.render_widget(
                Paragraph::new(metrics.bottom.clone())
                    .style(Style::new().fg(t.foreground))
                    .wrap(FORM_WRAP),
                area,
            );
            if let Some(field) = &metrics.field {
                let rows_above = Paragraph::new(metrics.bottom[..field.row].to_vec())
                    .wrap(FORM_WRAP)
                    .line_count(metrics.inner_width);
                return painted_caret(frame.buffer_mut(), area, &field.caret, rows_above);
            }
        }
        None
    }

    pub fn height(&self, width: u16, max_bottom: u16) -> u16 {
        self.metrics(width, max_bottom)
            .map_or(0, |metrics| metrics.height)
    }

    #[cfg(test)]
    fn body_build_count(&self) -> u64 {
        self.body_cache
            .borrow()
            .as_ref()
            .map_or(0, |cache| cache.builds)
    }

    #[cfg(test)]
    fn build_lines(&self) -> Vec<Line<'static>> {
        let Some(request) = self.queue.front() else {
            return vec![];
        };
        let mut lines = self.build_top_chrome(request);
        let body = self.body_snapshot(request, 78);
        lines.extend(body.iter().map(snapshot_line_to_line));
        let show_toggle = self.expanded || body.len() as u16 > COLLAPSED_BODY_ROWS;
        let (bottom, _) = self.build_bottom_chrome(request, show_toggle, false);
        lines.extend(bottom);
        lines
    }
}

fn wrapped_rows(lines: &[Line<'static>], width: u16) -> u16 {
    Paragraph::new(lines.to_vec())
        .wrap(FORM_WRAP)
        .line_count(width.max(1))
        .min(u16::MAX as usize) as u16
}

fn compute_viewport(
    inner_height: u16,
    top_rows: u16,
    bottom_rows: u16,
    body_rows: u16,
    expanded: bool,
) -> (u16, bool) {
    let space = inner_height.saturating_sub(top_rows.saturating_add(bottom_rows));
    let desired = if expanded {
        body_rows
    } else {
        body_rows.min(COLLAPSED_BODY_ROWS)
    };
    let overflow = space > 0 && (desired > space || body_rows > desired);
    let viewport = if overflow {
        desired.min(space.saturating_sub(1))
    } else {
        desired.min(space)
    };
    (viewport, overflow)
}

fn snapshot_line_to_line(line: &SnapshotLine) -> Line<'static> {
    let spans: Vec<Span<'static>> = line
        .spans
        .iter()
        .map(|span| Span::styled(span.text.clone(), resolve_span_style(&span.style)))
        .collect();
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use std::env;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use maki_agent::permissions::PermissionAnswer;
    use maki_agent::types::{InlineStyle, SpanStyle};
    use maki_config::ToolKey;
    use maki_config::project::{TrustQuestion, TrustState};
    use maki_lua::PermissionViewReason;
    use maki_storage::trusted_folders::CanonicalFolder;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Position;
    use test_case::test_case;

    use super::{
        CONFIRM_ALLOW_PROJECT_HINTS, CONFIRM_ALLOW_PROJECT_SESSION_HINTS,
        CONFIRM_DENY_PROJECT_HINTS, CONFIRM_DENY_PROJECT_SESSION_HINTS, Overlay, PermissionPrompt,
        ProjectAnswers, PromptState, QUEUED_NOTICE, TRUST_TO_SAVE_NOTICE, UNTRUSTED_DURABLE_ANSWER,
        UNTRUSTED_NOTICE,
    };

    const MAIN_ID: &str = "id";
    const SUB_ID: &str = "id-2";
    const SUB_AGENT: &str = "sub-2";
    const SESSION_ID: &str = "session";

    fn push_ask(
        prompt: &mut PermissionPrompt,
        id: &str,
        tool: ToolKey,
        scopes: Vec<String>,
        subagent_id: Option<String>,
        project_answers: ProjectAnswers,
        reason: Option<String>,
    ) {
        prompt.push(
            id.into(),
            tool,
            serde_json::Value::Null,
            scopes,
            subagent_id,
            None,
            SESSION_ID.into(),
            project_answers,
            reason,
        );
    }

    fn open_with(prompt: &mut PermissionPrompt, project_answers: ProjectAnswers) {
        push_ask(
            prompt,
            MAIN_ID,
            ToolKey::native("bash"),
            vec!["execute".into()],
            None,
            project_answers,
            None,
        );
    }

    fn push_subagent_ask(prompt: &mut PermissionPrompt) {
        push_ask(
            prompt,
            SUB_ID,
            ToolKey::native("read"),
            vec!["/tmp/x".into()],
            Some(SUB_AGENT.into()),
            ProjectAnswers::Saved,
            None,
        );
    }

    /// Most tests only care about the answer, not the ask it came back with.
    fn answer(prompt: &mut PermissionPrompt, key: KeyEvent) -> Option<PermissionAnswer> {
        prompt.handle_key(key).map(|answered| answered.answer)
    }

    fn open_prompt() -> PermissionPrompt {
        let mut prompt = PermissionPrompt::new();
        open_with(&mut prompt, ProjectAnswers::Saved);
        prompt
    }

    fn rendered(prompt: &PermissionPrompt) -> String {
        prompt
            .build_lines()
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect()
    }

    fn ctrl_c() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn ctrl_c_denies() {
        let mut prompt = open_prompt();
        assert_eq!(answer(&mut prompt, ctrl_c()), Some(PermissionAnswer::Deny));
        // Also test from editing state
        let mut prompt2 = open_prompt();
        prompt2.handle_key(key(KeyCode::Char('n')));
        prompt2.handle_key(key(KeyCode::Char('t')));
        assert_eq!(answer(&mut prompt2, ctrl_c()), Some(PermissionAnswer::Deny));
    }

    #[test]
    fn n_goes_to_deny_editing() {
        let mut prompt = open_prompt();
        assert_eq!(answer(&mut prompt, key(KeyCode::Char('n'))), None);
        assert_eq!(prompt.state, PromptState::DenyEditing);
    }

    #[test]
    fn deny_editing_esc_returns_to_normal() {
        let mut prompt = open_prompt();
        prompt.handle_key(key(KeyCode::Char('n')));
        prompt.handle_key(key(KeyCode::Char('t')));
        assert_eq!(answer(&mut prompt, key(KeyCode::Esc)), None);
        assert_eq!(prompt.state, PromptState::Normal);
        assert!(prompt.buffer.value().is_empty());
    }

    #[test]
    fn deny_editing_enter_empty_sends_deny() {
        let mut prompt = open_prompt();
        prompt.handle_key(key(KeyCode::Char('n')));
        assert_eq!(
            answer(&mut prompt, key(KeyCode::Enter)),
            Some(PermissionAnswer::Deny)
        );
    }

    #[test]
    fn deny_editing_with_text_sends_guidance() {
        let mut prompt = open_prompt();
        prompt.handle_key(key(KeyCode::Char('n')));
        prompt.handle_paste("Use cat");
        assert_eq!(
            answer(&mut prompt, key(KeyCode::Enter)),
            Some(PermissionAnswer::DenyWithGuidance("Use cat".into()))
        );
    }

    #[test]
    fn handle_paste_lands_only_in_the_deny_editor() {
        let mut prompt = open_prompt();
        prompt.handle_paste("dropped");
        assert_eq!(prompt.buffer.value(), "");
        prompt.handle_key(key(KeyCode::Char('n')));
        prompt.handle_paste("accepted");
        assert_eq!(prompt.buffer.value(), "accepted");
    }

    #[test]
    fn wildcard_tool_key_opens() {
        let mut prompt = PermissionPrompt::new();
        push_ask(
            &mut prompt,
            MAIN_ID,
            ToolKey::Wildcard,
            vec![],
            None,
            ProjectAnswers::Saved,
            None,
        );
        assert!(prompt.is_open());
    }

    /// Parallel subagents each park a tool call on their own ask. An ask that
    /// lands while another is on screen has to wait its turn, not replace it:
    /// the replaced one would never be answered and its tool call would hang.
    #[test]
    fn a_second_request_waits_behind_the_one_on_screen() {
        let mut prompt = open_prompt();
        push_subagent_ask(&mut prompt);

        assert!(rendered(&prompt).contains(QUEUED_NOTICE));

        prompt.handle_key(key(KeyCode::Char('n')));
        prompt.handle_paste("main only");
        let first = prompt.handle_key(key(KeyCode::Enter)).expect("an answer");
        assert_eq!(first.id, MAIN_ID);
        assert_eq!(first.subagent_id, None);
        assert_eq!(
            first.answer,
            PermissionAnswer::DenyWithGuidance("main only".into())
        );

        assert!(prompt.is_open(), "the queued ask takes the panel");
        assert!(!rendered(&prompt).contains(QUEUED_NOTICE));

        // 'y' only answers if the half-typed deny left with the ask it was typed
        // for, otherwise it is still landing in the buffer.
        let second = prompt
            .handle_key(key(KeyCode::Char('y')))
            .expect("an answer");
        assert_eq!(second.id, SUB_ID);
        assert_eq!(second.subagent_id.as_deref(), Some(SUB_AGENT));
        assert_eq!(second.answer, PermissionAnswer::AllowOnce);
        assert!(!prompt.is_open());
    }

    #[test]
    fn a_cancelled_subagent_takes_its_request_with_it() {
        let mut prompt = PermissionPrompt::new();
        push_subagent_ask(&mut prompt);
        open_with(&mut prompt, ProjectAnswers::Saved);
        prompt.handle_key(key(KeyCode::Char('n')));

        prompt.drop_subagent(SUB_AGENT);

        let answered = prompt
            .handle_key(key(KeyCode::Char('y')))
            .expect("the ask behind it moves up with a clean entry state");
        assert_eq!(answered.id, MAIN_ID);
        assert!(!prompt.is_open());
    }

    /// The always-answers are scoped to the project, and the hint has to say so
    /// before the user commits to one. In an untrusted folder the answer only
    /// holds for the session, and the hint says that instead.
    #[test_case(KeyCode::Char('a'), ProjectAnswers::Saved, PromptState::ConfirmAllowAlwaysProject, CONFIRM_ALLOW_PROJECT_HINTS ; "allow_always")]
    #[test_case(KeyCode::Char('d'), ProjectAnswers::Saved, PromptState::ConfirmDenyAlwaysProject, CONFIRM_DENY_PROJECT_HINTS ; "deny_always")]
    #[test_case(KeyCode::Char('a'), ProjectAnswers::SessionOnly, PromptState::ConfirmAllowAlwaysProject, CONFIRM_ALLOW_PROJECT_SESSION_HINTS ; "allow_always_untrusted")]
    #[test_case(KeyCode::Char('d'), ProjectAnswers::SessionOnly, PromptState::ConfirmDenyAlwaysProject, CONFIRM_DENY_PROJECT_SESSION_HINTS ; "deny_always_untrusted")]
    fn project_answers_confirm_before_they_apply(
        code: KeyCode,
        project_answers: ProjectAnswers,
        expected: PromptState,
        hints: &[(&str, &str)],
    ) {
        let mut prompt = PermissionPrompt::new();
        open_with(&mut prompt, project_answers);

        assert_eq!(answer(&mut prompt, key(code)), None);

        assert_eq!(prompt.state, expected);
        let text = rendered(&prompt);
        assert!(text.contains(hints[0].1), "hint missing from: {text}");
    }

    /// The project answers stay on the screen in an untrusted folder, so the
    /// prompt has to say how long they last and what would make them stick.
    #[test_case(ProjectAnswers::Saved, &[] ; "trusted_folder_says_nothing")]
    #[test_case(ProjectAnswers::SessionOnly, &[UNTRUSTED_NOTICE, UNTRUSTED_DURABLE_ANSWER] ; "untrusted_folder_warns")]
    #[test_case(ProjectAnswers::SessionUntilTrusted, &[UNTRUSTED_NOTICE, TRUST_TO_SAVE_NOTICE] ; "vacant_folder_points_at_trust")]
    fn untrusted_folder_notice_follows_trust(project_answers: ProjectAnswers, expected: &[&str]) {
        let mut prompt = PermissionPrompt::new();
        open_with(&mut prompt, project_answers);

        let text = rendered(&prompt);
        for notice in [
            UNTRUSTED_NOTICE,
            UNTRUSTED_DURABLE_ANSWER,
            TRUST_TO_SAVE_NOTICE,
        ] {
            assert_eq!(
                text.contains(notice),
                expected.contains(&notice),
                "{notice:?} in: {text}"
            );
        }
        assert_eq!(
            answer(&mut prompt, key(KeyCode::Char('a'))),
            None,
            "the project answer stays available either way"
        );
    }

    /// Only a folder with nothing to load may point at `/trust`. Anywhere else
    /// that yes runs repository code the card already asked about, a declined
    /// folder included.
    #[test_case(true, |_| TrustState::Inert, ProjectAnswers::Saved ; "trusted_project_saves")]
    #[test_case(false, TrustState::Vacant, ProjectAnswers::SessionUntilTrusted ; "vacant_points_at_trust")]
    #[test_case(false, TrustState::Unanswered, ProjectAnswers::SessionOnly ; "unanswered")]
    #[test_case(false, TrustState::Declined, ProjectAnswers::SessionOnly ; "declined")]
    #[test_case(false, |_| TrustState::Inert, ProjectAnswers::SessionOnly ; "inert")]
    fn project_answers_follow_trust(
        project_trusted: bool,
        trust: fn(TrustQuestion) -> TrustState,
        expected: ProjectAnswers,
    ) {
        let folder = CanonicalFolder::resolve(&env::temp_dir()).unwrap();
        let trust = trust(TrustQuestion::for_folder(&folder));

        assert_eq!(ProjectAnswers::new(project_trusted, &trust), expected);
    }

    const ASK_REASON: &str = "plugin wants a human to look";
    const WHY_LABEL: &str = "why";

    #[test_case(Some(ASK_REASON) ; "with_reason")]
    #[test_case(None ; "without_reason")]
    fn why_row_follows_reason(reason: Option<&str>) {
        let mut prompt = PermissionPrompt::new();
        push_ask(
            &mut prompt,
            MAIN_ID,
            ToolKey::native("bash"),
            vec!["execute".into()],
            None,
            ProjectAnswers::Saved,
            reason.map(str::to_owned),
        );

        let why_row = prompt.build_lines().iter().find_map(|line| {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            text.trim_start()
                .starts_with(WHY_LABEL)
                .then(|| text.trim_start()[WHY_LABEL.len()..].trim().to_owned())
        });
        assert_eq!(why_row.as_deref(), reason);
    }

    const LONG_SCOPES: usize = 12;
    const RENDER_WIDTH: u16 = 100;
    const RENDER_HEIGHT: u16 = 30;

    fn long_prompt() -> PermissionPrompt {
        let mut prompt = PermissionPrompt::new();
        let scopes = (1..=LONG_SCOPES)
            .map(|i| format!("/tmp/scope-{i:02}"))
            .collect();
        push_ask(
            &mut prompt,
            MAIN_ID,
            ToolKey::native("read"),
            scopes,
            None,
            ProjectAnswers::Saved,
            None,
        );
        prompt
    }

    fn render_prompt(
        prompt: &mut PermissionPrompt,
        width: u16,
        height: u16,
    ) -> (String, Option<Position>) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut caret = None;
        terminal
            .draw(|frame| {
                caret = prompt.view(frame, frame.area());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let mut text = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                if let Some(cell) = buf.cell((x, y)) {
                    text.push_str(cell.symbol());
                }
            }
            text.push('\n');
        }
        (text, caret)
    }

    fn render_natural(prompt: &mut PermissionPrompt) -> String {
        let height = prompt.height(RENDER_WIDTH, RENDER_HEIGHT);
        render_prompt(prompt, RENDER_WIDTH, height).0
    }

    #[test]
    fn oversized_body_scrolls_while_chrome_stays_fixed() {
        let mut prompt = long_prompt();
        let (screen, _) = render_prompt(&mut prompt, RENDER_WIDTH, RENDER_HEIGHT);
        assert!(screen.contains("Permission Required"), "{screen}");
        assert!(screen.contains("tool"), "{screen}");
        assert!(screen.contains("Allow"), "{screen}");
        assert!(screen.contains("lines 1-6 of 12"), "{screen}");
        assert!(!screen.contains("scope-12"), "{screen}");

        for _ in 0..LONG_SCOPES {
            prompt.handle_key(key(KeyCode::Char('j')));
        }
        let (screen, _) = render_prompt(&mut prompt, RENDER_WIDTH, RENDER_HEIGHT);
        assert!(screen.contains("tool"), "{screen}");
        assert!(screen.contains("Allow"), "{screen}");
        assert!(screen.contains("lines 7-12 of 12"), "{screen}");
        assert!(screen.contains("scope-12"), "{screen}");
        assert!(!screen.contains("scope-01"), "{screen}");
    }

    #[test]
    fn short_body_has_no_scroll_or_expand_affordance() {
        let mut prompt = open_prompt();
        let (screen, _) = render_prompt(&mut prompt, RENDER_WIDTH, RENDER_HEIGHT);
        assert!(screen.contains("scope"), "{screen}");
        assert!(!screen.contains("lines "), "{screen}");
        assert!(!screen.contains("Expand"), "{screen}");
        assert!(!screen.contains("Scroll"), "{screen}");
    }

    #[test]
    fn expand_and_collapse_toggle_the_body_without_answering() {
        let mut prompt = long_prompt();
        let collapsed_height = prompt.height(RENDER_WIDTH, RENDER_HEIGHT);
        let collapsed = render_natural(&mut prompt);
        assert!(collapsed.contains("Expand"), "{collapsed}");
        assert!(!collapsed.contains("scope-12"), "{collapsed}");

        assert!(prompt.handle_key(key(KeyCode::Char('e'))).is_none());
        assert!(prompt.expanded());
        assert!(prompt.is_open());
        let expanded = render_natural(&mut prompt);
        assert!(expanded.contains("Collapse"), "{expanded}");
        assert!(expanded.contains("scope-12"), "{expanded}");
        assert!(prompt.height(RENDER_WIDTH, RENDER_HEIGHT) > collapsed_height);

        assert!(prompt.handle_key(key(KeyCode::Char('e'))).is_none());
        assert!(!prompt.expanded());
        assert!(prompt.is_open());
        let collapsed = render_natural(&mut prompt);
        assert!(collapsed.contains("Expand"), "{collapsed}");
        assert!(!collapsed.contains("scope-12"), "{collapsed}");
    }

    #[test_case(KeyCode::Char('j') ; "j")]
    #[test_case(KeyCode::Char('k') ; "k")]
    #[test_case(KeyCode::PageUp ; "page_up")]
    #[test_case(KeyCode::PageDown ; "page_down")]
    #[test_case(KeyCode::Home ; "home")]
    #[test_case(KeyCode::End ; "end")]
    #[test_case(KeyCode::Char('e') ; "expand")]
    fn view_keys_never_answer_or_cancel(code: KeyCode) {
        let mut prompt = long_prompt();
        assert!(prompt.handle_key(key(code)).is_none());
        assert!(prompt.is_open());
        assert_eq!(prompt.state, PromptState::Normal);
    }

    #[test]
    fn queue_front_change_resets_view_state() {
        let mut prompt = long_prompt();
        push_subagent_ask(&mut prompt);
        prompt.handle_key(key(KeyCode::Char('e')));
        prompt.handle_key(key(KeyCode::Char('j')));
        assert!(prompt.expanded());
        assert_eq!(prompt.scroll, 1);

        assert!(prompt.handle_key(key(KeyCode::Char('y'))).is_some());
        assert!(prompt.is_open());
        assert!(!prompt.expanded());
        assert_eq!(prompt.scroll, 0);
        assert!(prompt.custom_body.is_none());
    }

    #[test]
    fn deny_editor_and_caret_stay_pinned_on_an_overflowing_prompt() {
        let mut prompt = long_prompt();
        for _ in 0..3 {
            prompt.handle_key(key(KeyCode::Char('j')));
        }
        let offset = prompt.scroll;
        prompt.handle_key(key(KeyCode::Char('n')));
        assert_eq!(prompt.state, PromptState::DenyEditing);
        assert_eq!(prompt.scroll, offset);

        let (screen, caret) = render_prompt(&mut prompt, RENDER_WIDTH, RENDER_HEIGHT);
        assert!(caret.is_some(), "the deny editor caret must stay visible");
        assert!(screen.contains("guide"), "{screen}");
        assert!(screen.contains("Enter"), "{screen}");
        assert!(screen.contains("Cancel"), "{screen}");
        assert!(screen.contains("lines "), "{screen}");
        let caret = caret.unwrap();
        assert!(
            caret.y >= 2,
            "caret must sit below the top chrome: {caret:?}"
        );
    }

    #[test]
    fn height_never_exceeds_max_bottom() {
        let mut prompt = long_prompt();
        prompt.handle_key(key(KeyCode::Char('e')));
        for max_bottom in [4, 8, 12, 16] {
            assert!(prompt.height(RENDER_WIDTH, max_bottom) <= max_bottom);
        }
    }

    #[test]
    fn view_request_projects_the_model_and_pre_highlights_the_default_body() {
        use maki_agent::{
            BashAnalysis, PermissionPromptDetails, PermissionPromptModel, PromptCause,
            PromptCauseKind, PromptHighlight, PromptScopeRule, PromptToolFacts,
        };

        let cause = PromptCause::at_scope(PromptCauseKind::NoMatchingAllowRule, "echo hi");
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("bash"),
            serde_json::json!({"command": "echo hi", "description": "say hi"}),
            vec!["echo hi".into()],
            None,
            PermissionPromptDetails {
                allow_scopes: vec!["echo *".into()],
                scope_rules: vec![PromptScopeRule {
                    scope: "echo hi".into(),
                    rule: Some("echo *".into()),
                    cause: Some(cause.clone()),
                    ..Default::default()
                }],
                facts: PromptToolFacts {
                    description: Some("say hi".into()),
                    ..Default::default()
                },
                bash: Some(BashAnalysis {
                    steps: vec!["echo hi".into()],
                    ..Default::default()
                }),
                cause: Some(cause),
                session_id: "sess".into(),
                reason_is_content: false,
                ..Default::default()
            },
        );
        let mut prompt = PermissionPrompt::new();
        prompt.push_model(model.clone(), ProjectAnswers::Saved);
        let theme_gen = maki_highlight::theme_generation();
        let req = prompt
            .view_request(1, 60, 8, PermissionViewReason::Open, 3, 4, theme_gen)
            .expect("view request");
        assert_eq!(req.tool, model.tool.to_string());
        assert_eq!(req.tool_id, model.id);
        assert_eq!(req.input, model.input);
        assert_eq!(req.scopes, model.scopes);
        assert_eq!(req.allow_scopes, ["echo *"]);
        assert_eq!(req.session_id, "sess");
        assert_eq!(req.layout_reason, PermissionViewReason::Open);
        assert_eq!(req.layer_revision, 3);
        assert_eq!(req.permission_revision, 4);
        let highlight: PromptHighlight = req.highlight.clone().expect("highlight data");
        assert_eq!(highlight.theme_generation, theme_gen);
        assert_eq!(highlight.lines, req.builtin_body);
        assert!(
            req.builtin_body
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| { matches!(&span.style, SpanStyle::Inline(InlineStyle { .. })) }),
            "bash value spans carry host-highlighted inline styles"
        );
    }

    #[test]
    fn large_default_bodies_fall_back_to_plain_snapshots() {
        use maki_agent::{BashAnalysis, PermissionPromptDetails, PermissionPromptModel};

        let scopes: Vec<String> = (0..600).map(|i| format!("scope-{i:03}")).collect();
        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("bash"),
            serde_json::json!({"command": "echo hi"}),
            scopes,
            None,
            PermissionPromptDetails {
                bash: Some(BashAnalysis {
                    steps: vec!["echo hi".into()],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let mut prompt = PermissionPrompt::new();
        prompt.push_model(model, ProjectAnswers::Saved);
        let req = prompt
            .view_request(
                1,
                60,
                8,
                PermissionViewReason::Open,
                0,
                0,
                maki_highlight::theme_generation(),
            )
            .expect("view request");
        assert!(req.highlight.is_none());
        assert!(
            req.builtin_body
                .iter()
                .flat_map(|line| &line.spans)
                .all(|span| !matches!(span.style, SpanStyle::Inline(_))),
            "over budget bodies stay plain"
        );
    }

    #[test]
    fn body_cache_reuses_blocks_without_rebuild_on_measure_and_invalidates() {
        use maki_agent::{BashAnalysis, PermissionPromptDetails, PermissionPromptModel};

        let model = PermissionPromptModel::new(
            "id".into(),
            ToolKey::native("bash"),
            serde_json::json!({"command": "echo hi"}),
            vec!["echo hi".into()],
            None,
            PermissionPromptDetails {
                bash: Some(BashAnalysis {
                    steps: vec!["echo hi".into()],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let mut prompt = PermissionPrompt::new();
        prompt.push_model(model, ProjectAnswers::Saved);
        let theme_gen = maki_highlight::theme_generation();
        prompt
            .view_request(1, 60, 8, PermissionViewReason::Open, 0, 0, theme_gen)
            .expect("view request");
        assert_eq!(prompt.body_build_count(), 1);
        let _ = prompt.metrics(62, 20);
        let _ = prompt.metrics(62, 20);
        assert_eq!(
            prompt.body_build_count(),
            1,
            "metrics reads the cached body"
        );
        prompt
            .view_request(1, 40, 8, PermissionViewReason::Resize, 0, 0, theme_gen)
            .expect("view request");
        assert_eq!(prompt.body_build_count(), 2, "width invalidates");
        prompt
            .view_request(1, 40, 8, PermissionViewReason::Theme, 0, 0, theme_gen + 1)
            .expect("view request");
        assert_eq!(prompt.body_build_count(), 3, "theme invalidates");
        prompt.handle_key(key(KeyCode::Char('e')));
        let _ = prompt.metrics(42, 20);
        assert_eq!(prompt.body_build_count(), 4, "expanded state invalidates");
    }

    #[test]
    fn queued_prompts_keep_their_own_display_projection() {
        use maki_agent::{
            BashAnalysis, PermissionPromptDetails, PermissionPromptModel, PromptDisplay,
        };

        fn model(id: &str, command: &str, effective: &str) -> PermissionPromptModel {
            PermissionPromptModel::new(
                id.into(),
                ToolKey::native("bash"),
                serde_json::json!({"command": command}),
                vec![command.into()],
                None,
                PermissionPromptDetails {
                    bash: Some(BashAnalysis {
                        steps: vec![command.into()],
                        ..Default::default()
                    }),
                    display: Some(PromptDisplay {
                        effective_command: Some(effective.into()),
                        rewritten: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
        }

        let mut prompt = PermissionPrompt::new();
        prompt.push_model(
            model("first", "echo one", "printf one"),
            ProjectAnswers::Saved,
        );
        prompt.push_model(
            model("second", "echo two", "printf two"),
            ProjectAnswers::Saved,
        );
        let text = |req: &maki_lua::PermissionPromptViewRequest| -> String {
            req.builtin_body
                .iter()
                .flat_map(|line| line.spans.iter())
                .map(|span| span.text.as_str())
                .collect()
        };
        let theme_gen = maki_highlight::theme_generation();
        let first = prompt
            .view_request(1, 60, 8, PermissionViewReason::Open, 0, 0, theme_gen)
            .expect("first");
        assert!(text(&first).contains("printf one"));
        assert!(text(&first).contains("display-only"));
        assert!(!text(&first).contains("printf two"));

        assert_eq!(
            answer(&mut prompt, key(KeyCode::Char('y'))),
            Some(PermissionAnswer::AllowOnce)
        );
        let second = prompt
            .view_request(2, 60, 8, PermissionViewReason::Open, 0, 0, theme_gen)
            .expect("second");
        assert!(text(&second).contains("printf two"));
        assert!(!text(&second).contains("printf one"));
    }

    #[test]
    fn refresh_project_answers_updates_the_front_request_once() {
        let mut prompt = PermissionPrompt::new();
        open_with(&mut prompt, ProjectAnswers::Saved);
        assert!(prompt.refresh_project_answers(ProjectAnswers::SessionOnly));
        assert!(!prompt.refresh_project_answers(ProjectAnswers::SessionOnly));
        assert_eq!(
            prompt.front_project_answers(),
            Some(ProjectAnswers::SessionOnly)
        );
        let req = prompt
            .view_request(
                1,
                60,
                8,
                PermissionViewReason::Open,
                0,
                0,
                maki_highlight::theme_generation(),
            )
            .expect("view request");
        assert_eq!(req.project_answers, "session_only");
        assert!(!req.project_trusted);
    }
}
