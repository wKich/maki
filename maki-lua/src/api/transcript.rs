use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use maki_agent::cancel::CancelToken;
use maki_agent::{BufferSnapshot, SpanStyle};
use maki_lua_macro::{lua_fn, lua_table};
use maki_providers::plugin::DeclAuthority;
use mlua::{Function, Lua, Result as LuaResult, Table, Value};
use tokio::time::timeout;

use crate::api::ui::buf::{buf_from_reply, parse_style};
use crate::api::util::convert::TableExt;
use crate::plugin_permissions::{Permission, PluginReach};
use crate::runtime::{
    ConfigScope, INTERRUPT_DEADLINE_MSG, plugin_loaded, run_abandonable, strip_traceback,
    warn_plugin_once,
};

const USER_PREFIX: &str = "user";
const MAKI_PREFIX: &str = "maki";
const KIND_MESSAGE: &str = "message";
const KIND_GROUP: &str = "group";
const KIND_CUSTOM: &str = "custom";
const REGISTER_VIEW: &str = "register_transcript_view";
const INVALID_VIEW_NAME_ERR: &str = "a transcript view name must be non-empty and have no `.`";
const INVALID_LAYOUT_ERR: &str = "transcript view `layout` must be a function";
const RESERVED_PLUGIN_ERR: &str =
    "a plugin named '{plugin}' cannot register transcript views: that prefix is reserved";
const DUPLICATE_VIEW_ERR: &str = "transcript view '{view}' is already registered";
const MISSING_VIEW_ERR: &str = "transcript view '{view}' is not registered";
const THREW_ERR: &str = "transcript view '{view}' failed: {error}";
const TIMED_OUT_ERR: &str = "transcript view '{view}' exceeded its deadline";
const INVALID_ITEM_ERR: &str = "transcript view '{view}' returned an invalid item: {why}";
const REDACTED_WARNING: &str = "transcript view '{view}' runs without `session_read`: its rows \
     carry kinds, tools, statuses and counts but no headers, commands, paths, diffs, or \
     instruction paths";
const GUTTER_TEXT_KEY: &str = "text";
const GUTTER_STYLE_KEY: &str = "style";
const GUTTER_SPINS_KEY: &str = "spins";

pub const LAYOUT_DEADLINE: Duration = Duration::from_millis(500);

const ROW_ALWAYS_FIELDS: usize = 6;

/// The kinds a transcript row can have, as `layout` sees them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowKind {
    #[default]
    User,
    Assistant,
    Thinking,
    Tool,
    Notice,
    Error,
    Done,
    PluginItem,
}

impl RowKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Thinking => "thinking",
            Self::Tool => "tool",
            Self::Notice => "notice",
            Self::Error => "error",
            Self::Done => "done",
            Self::PluginItem => "plugin_item",
        }
    }
}

/// One message as the provider sees it: enough metadata to group and
/// summarize, never a message or tool output body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptRow {
    pub index: usize,
    pub kind: RowKind,
    pub tool: Option<Arc<str>>,
    pub status: Option<&'static str>,
    pub running: bool,
    pub failed: bool,
    pub header: Option<Arc<str>>,
    pub command: Option<Arc<str>>,
    pub annotation: Option<Arc<str>>,
    pub path: Option<Arc<str>>,
    pub diff: Option<(usize, usize)>,
    pub lines: Option<usize>,
    pub instructions: Arc<[Arc<str>]>,
    pub usage: Option<Arc<str>>,
    pub timestamp: Option<Arc<str>>,
    pub task_end: Option<&'static str>,
    pub background: bool,
    pub progress_update: bool,
}

/// Where a layout starts and what it draws against.
#[derive(Clone, Debug, Default)]
pub struct TranscriptCtx {
    pub view: Arc<str>,
    /// Absolute index of the first row passed to `layout`.
    pub start: usize,
    /// Body columns available after the gutter.
    pub width: u16,
    pub reason: &'static str,
    pub live_thinking: bool,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    /// Group ids the reader has expanded.
    pub expanded: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptGroup {
    pub id: String,
    pub first: usize,
    pub last: usize,
    pub body: BufferSnapshot,
    pub gutter: Option<String>,
    pub gutter_style: SpanStyle,
    pub gutter_spins: bool,
    /// The group claims the streaming thought, so the host hides its own row.
    pub live: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TranscriptItem {
    Message { index: usize },
    Group(TranscriptGroup),
}

impl TranscriptItem {
    pub fn first(&self) -> usize {
        match self {
            Self::Message { index } => *index,
            Self::Group(group) => group.first,
        }
    }

    pub fn last(&self) -> usize {
        match self {
            Self::Message { index } => *index,
            Self::Group(group) => group.last,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TranscriptLayoutReply {
    Layout(Vec<TranscriptItem>),
    Declined,
    Missing,
    Invalid(String),
    Failed(String),
}

impl TranscriptLayoutReply {
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Layout(_) | Self::Declined => None,
            Self::Missing => Some("not registered"),
            Self::Invalid(why) | Self::Failed(why) => Some(why),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptViewInfo {
    pub name: Arc<str>,
    pub plugin: Arc<str>,
    pub incremental: bool,
    pub redacted: bool,
}

#[derive(Clone, Default)]
pub struct TranscriptViewSnapshot {
    pub views: Vec<TranscriptViewInfo>,
    pub generation: u64,
}

impl TranscriptViewSnapshot {
    pub fn names(&self) -> impl Iterator<Item = &Arc<str>> {
        self.views.iter().map(|view| &view.name)
    }
}

#[derive(Clone)]
pub struct TranscriptViewReader(Arc<ArcSwap<TranscriptViewSnapshot>>);

impl TranscriptViewReader {
    pub fn empty() -> Self {
        Self(Arc::new(ArcSwap::from_pointee(
            TranscriptViewSnapshot::default(),
        )))
    }

    pub fn load(&self) -> arc_swap::Guard<Arc<TranscriptViewSnapshot>> {
        self.0.load()
    }

    pub fn from_views(views: Vec<TranscriptViewInfo>) -> Self {
        Self(Arc::new(ArcSwap::from_pointee(TranscriptViewSnapshot {
            views,
            generation: 1,
        })))
    }
}

pub(crate) struct TranscriptViewWriter {
    store: Arc<ArcSwap<TranscriptViewSnapshot>>,
    generation: AtomicU64,
}

impl TranscriptViewWriter {
    pub fn new() -> (Self, TranscriptViewReader) {
        let inner = Arc::new(ArcSwap::from_pointee(TranscriptViewSnapshot::default()));
        (
            Self {
                store: Arc::clone(&inner),
                generation: AtomicU64::new(0),
            },
            TranscriptViewReader(inner),
        )
    }

    fn publish(&self, views: Vec<TranscriptViewInfo>) {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.store
            .store(Arc::new(TranscriptViewSnapshot { views, generation }));
    }
}

struct TranscriptView {
    plugin: Arc<str>,
    layout: Function,
    incremental: bool,
    redacted: bool,
}

#[derive(Default)]
pub(crate) struct TranscriptViewStore(BTreeMap<Arc<str>, TranscriptView>);

fn publish(lua: &Lua) {
    let Some(store) = lua.app_data_ref::<TranscriptViewStore>() else {
        return;
    };
    let views = store
        .0
        .iter()
        .map(|(name, view)| TranscriptViewInfo {
            name: Arc::clone(name),
            plugin: Arc::clone(&view.plugin),
            incremental: view.incremental,
            redacted: view.redacted,
        })
        .collect();
    if let Some(writer) = lua.app_data_ref::<TranscriptViewWriter>() {
        writer.publish(views);
    }
}

pub(crate) fn clear_plugin_views(lua: &Lua, plugin: &str) {
    if let Some(mut store) = lua.app_data_mut::<TranscriptViewStore>() {
        store.0.retain(|_, view| view.plugin.as_ref() != plugin);
    }
    publish(lua);
}

/// The prefix a plugin's view names start with. Both `init.lua` files share
/// `user.`, built-ins ship as `maki.`, and everything else keeps its own
/// name. `user` and `maki` are refused to plugins so none can take the
/// names another plugin or the user's configs compose keys against.
fn view_prefix(plugin: &str, authority: DeclAuthority) -> Option<&str> {
    if plugin == ConfigScope::Global.label() || plugin == ConfigScope::Project.label() {
        return Some(USER_PREFIX);
    }
    if plugin == USER_PREFIX || plugin == MAKI_PREFIX {
        return None;
    }
    match authority {
        DeclAuthority::Bundled => Some(MAKI_PREFIX),
        DeclAuthority::ThirdParty | DeclAuthority::Config => Some(plugin),
    }
}

/// Registers a transcript view that decides how the chat groups rows and
/// what a collapsed group shows. The TUI keeps scrolling, search, expansion,
/// selection and streaming; a view only returns the layout.
///
/// The name is namespaced after your plugin, like `register_action`:
/// `register_transcript_view({ name = "quiet", ... })` in `init.lua` becomes
/// `"user.quiet"`, in a package `acme` it becomes `"acme.quiet"`, and a
/// built-in plugin registers under `"maki."`. Selecting the view happens
/// through `ui.transcript_view`.
///
/// `layout(rows, ctx)` runs synchronously and must not await. Return `nil` to
/// leave the transcript as it is, or a list of `message` and `group` items
/// that covers every row you received, in order:
///
/// ```lua
/// { kind = "message", index = 3 }
/// { kind = "group", id = "run-3", first = 3, last = 6,
///   body = maki.ui.buf({ scratch = true }):line("3 commands"),
///   gutter = { text = "●", style = "tool_success" } }
/// ```
///
/// A group hides `first..last` and shows `body`, a Buf the host snapshots
/// when `layout` returns. Named span styles follow the active theme. Clicking
/// a summary expands the hidden rows, which the host renders itself. `live =
/// true` on the last group claims the streaming thought.
///
/// Each row carries `index` and `kind` (`user`, `assistant`, `thinking`,
/// `tool`, `notice`, `error`, `done`, `plugin_item`), and when the host has
/// them `tool`, `status`, `running`, `failed`, `header`, `command`,
/// `annotation`, `path`, `diff` (`added`/`removed`), `lines`, `instructions`,
/// `usage`, `timestamp`, `task_end`, `background`, and `progress_update`. Rows
/// never carry message or tool output bodies.
///
/// `ctx` carries `start` (the absolute index of `rows[1]`), `width` (body
/// columns after the gutter), `reason` (`load`, `append`, `update`, `resize`,
/// `toggle`, `select`, `theme`), `live_thinking`, `session_id`, `task_id`, and
/// `ctx:is_expanded(id)`.
///
/// `incremental = true` lets the host pass only the rows after a change,
/// starting at `ctx.start`; return items for those rows only. The host may
/// still ask for the full transcript, so handle both.
///
/// Without `session_read` the content fields (`header`, `command`, `path`,
/// `diff`, `instructions`) are withheld and the host warns once; the view
/// still works from the structural fields.
///
/// @param opts table `{ name = "quiet", layout = fn, incremental = false }`.
/// @return (string) The full name to select, like `"user.quiet"`.
/// @example
/// -- One summary for each run of thinking and tool rows.
/// maki.api.register_transcript_view({
///   name = "quiet",
///   incremental = true,
///   layout = function(rows, ctx)
///     local items, run = {}, nil
///     for i = 1, #rows do
///       local row = rows[i]
///       if row.kind == "thinking" or row.kind == "tool" then
///         run = run or { first = row.index, count = 0 }
///         run.count = run.count + 1
///       else
///         if run then
///           items[#items + 1] = group(run)
///           run = nil
///         end
///         items[#items + 1] = { kind = "message", index = row.index }
///       end
///     end
///     if run then items[#items + 1] = group(run) end
///     return items
///   end,
/// })
#[lua_fn]
fn register_transcript_view(
    lua: &Lua,
    #[ctx] plugin: Arc<str>,
    #[ctx] reach: PluginReach,
    #[ctx] authority: DeclAuthority,
    opts: Table,
) -> LuaResult<String> {
    let Some(prefix) = view_prefix(&plugin, authority) else {
        return Err(mlua::Error::runtime(
            RESERVED_PLUGIN_ERR.replace("{plugin}", &plugin),
        ));
    };
    let name: String = opts.get("name")?;
    if name.is_empty() || name.contains('.') {
        return Err(mlua::Error::runtime(INVALID_VIEW_NAME_ERR));
    }
    let layout: Function = opts
        .get("layout")
        .map_err(|_| mlua::Error::runtime(INVALID_LAYOUT_ERR))?;
    let incremental = opts.opt_bool("incremental").unwrap_or(false);
    let full = Arc::<str>::from(format!("{prefix}.{name}"));
    let redacted = !reach.is_allowed(Permission::SessionRead);
    if !plugin_loaded(lua, &plugin) {
        tracing::debug!(view = %full, plugin = %plugin, "transcript view dropped: plugin unloaded");
        return Ok(full.to_string());
    }
    {
        let Some(mut store) = lua.app_data_mut::<TranscriptViewStore>() else {
            return Err(mlua::Error::runtime(
                MISSING_VIEW_ERR.replace("{view}", &full),
            ));
        };
        if store.0.contains_key(&full) {
            return Err(mlua::Error::runtime(
                DUPLICATE_VIEW_ERR.replace("{view}", &full),
            ));
        }
        store.0.insert(
            Arc::clone(&full),
            TranscriptView {
                plugin: Arc::clone(&plugin),
                layout,
                incremental,
                redacted,
            },
        );
    }
    if redacted {
        warn_plugin_once(lua, &plugin, REGISTER_VIEW, || {
            REDACTED_WARNING.replace("{view}", &full)
        });
    }
    publish(lua);
    Ok(full.to_string())
}

fn row_field_count(row: &TranscriptRow, redacted: bool) -> usize {
    let mut fields = usize::from(row.tool.is_some())
        + usize::from(row.status.is_some())
        + usize::from(row.annotation.is_some())
        + usize::from(row.lines.is_some())
        + usize::from(row.usage.is_some())
        + usize::from(row.timestamp.is_some())
        + usize::from(row.task_end.is_some())
        + ROW_ALWAYS_FIELDS;
    if !redacted {
        fields += usize::from(row.header.is_some())
            + usize::from(row.command.is_some())
            + usize::from(row.path.is_some())
            + usize::from(row.diff.is_some())
            + usize::from(!row.instructions.is_empty());
    }
    fields
}

fn row_to_lua(lua: &Lua, row: &TranscriptRow, redacted: bool) -> LuaResult<Table> {
    let t = lua.create_table_with_capacity(row_field_count(row, redacted), 0)?;
    t.set("index", row.index)?;
    t.set("kind", row.kind.as_str())?;
    if let Some(tool) = &row.tool {
        t.set("tool", &**tool)?;
    }
    if let Some(status) = row.status {
        t.set("status", status)?;
    }
    t.set("running", row.running)?;
    t.set("failed", row.failed)?;
    if !redacted {
        if let Some(header) = &row.header {
            t.set("header", &**header)?;
        }
        if let Some(command) = &row.command {
            t.set("command", &**command)?;
        }
        if let Some(path) = &row.path {
            t.set("path", &**path)?;
        }
        if let Some((added, removed)) = row.diff {
            let diff = lua.create_table()?;
            diff.set("added", added)?;
            diff.set("removed", removed)?;
            t.set("diff", diff)?;
        }
        if !row.instructions.is_empty() {
            let paths = lua.create_table_with_capacity(row.instructions.len(), 0)?;
            for (i, path) in row.instructions.iter().enumerate() {
                paths.raw_set(i + 1, &**path)?;
            }
            t.set("instructions", paths)?;
        }
    }
    if let Some(annotation) = &row.annotation {
        t.set("annotation", &**annotation)?;
    }
    if let Some(lines) = row.lines {
        t.set("lines", lines)?;
    }
    if let Some(usage) = &row.usage {
        t.set("usage", &**usage)?;
    }
    if let Some(timestamp) = &row.timestamp {
        t.set("timestamp", &**timestamp)?;
    }
    if let Some(task_end) = row.task_end {
        t.set("task_end", task_end)?;
    }
    t.set("background", row.background)?;
    t.set("progress_update", row.progress_update)?;
    Ok(t)
}

/// `rows` is a lazy table whose `__index` materializes one row and caches it
/// in the proxy: repeated reads in one layout call reuse the same table, while
/// a provider reading only the tail never pays for the rest.
fn rows_table(lua: &Lua, rows: Arc<Vec<TranscriptRow>>, redacted: bool) -> LuaResult<Table> {
    let table = lua.create_table()?;
    let len = rows.len();
    let index = lua.create_function(move |lua, (t, key): (Table, Value)| {
        let Value::Integer(key) = key else {
            return Ok(Value::Nil);
        };
        let Ok(one_based) = usize::try_from(key) else {
            return Ok(Value::Nil);
        };
        let Some(row) = one_based.checked_sub(1).and_then(|i| rows.get(i)) else {
            return Ok(Value::Nil);
        };
        let materialized = row_to_lua(lua, row, redacted)?;
        t.raw_set(key, &materialized)?;
        Ok(Value::Table(materialized))
    })?;
    let meta = lua.create_table()?;
    meta.set("__index", index)?;
    meta.set("__len", lua.create_function(move |_, _: Table| Ok(len))?)?;
    table.set_metatable(Some(meta))?;
    Ok(table)
}

fn ctx_table(lua: &Lua, ctx: &TranscriptCtx) -> LuaResult<Table> {
    let t = lua.create_table()?;
    t.set("start", ctx.start)?;
    t.set("width", ctx.width)?;
    t.set("reason", ctx.reason)?;
    t.set("live_thinking", ctx.live_thinking)?;
    if let Some(session) = &ctx.session_id {
        t.set("session_id", session.as_str())?;
    }
    if let Some(task) = &ctx.task_id {
        t.set("task_id", task.as_str())?;
    }
    let expanded: HashSet<String> = ctx.expanded.iter().cloned().collect();
    t.set(
        "is_expanded",
        lua.create_function(move |_, args: mlua::Variadic<Value>| {
            let id = args.last().and_then(|value| match value {
                Value::String(text) => text.to_str().ok(),
                _ => None,
            });
            Ok(id.is_some_and(|id| expanded.contains(&*id)))
        })?,
    )?;
    Ok(t)
}

fn group_from_lua(
    table: &Table,
    view: &str,
    start: usize,
    end: usize,
) -> Result<TranscriptGroup, String> {
    let Ok(id) = table.get::<String>("id") else {
        return Err(invalid_item(view, "a group needs a string `id`"));
    };
    if id.is_empty() {
        return Err(invalid_item(view, "a group needs a non-empty `id`"));
    }
    let (Ok(first), Ok(last)) = (table.get::<usize>("first"), table.get::<usize>("last")) else {
        return Err(invalid_item(
            view,
            "a group needs numeric `first` and `last`",
        ));
    };
    if first < start || last < first || last >= end {
        return Err(invalid_item(view, "a group range is out of bounds"));
    }
    let Ok(body) = table.get::<Value>("body") else {
        return Err(invalid_item(view, "a group needs a Buf `body`"));
    };
    let Some(buf) = buf_from_reply(&body) else {
        return Err(invalid_item(view, "a group needs a Buf `body`"));
    };
    let gutter = match table.opt::<Table>("gutter") {
        Ok(None) => None,
        Ok(Some(gutter)) => {
            let Ok(text) = gutter.get::<String>(GUTTER_TEXT_KEY) else {
                return Err(invalid_item(view, "a group `gutter` needs a string `text`"));
            };
            let style = match gutter.opt::<Value>(GUTTER_STYLE_KEY) {
                Ok(Some(style)) => match parse_style(&style) {
                    Ok(style) => style,
                    Err(_) => {
                        return Err(invalid_item(view, "a group `gutter` has an invalid style"));
                    }
                },
                Ok(None) => SpanStyle::Default,
                Err(_) => return Err(invalid_item(view, "a group `gutter` has an invalid style")),
            };
            Some((
                text,
                style,
                gutter.opt_bool(GUTTER_SPINS_KEY).unwrap_or(false),
            ))
        }
        Err(_) => return Err(invalid_item(view, "a group `gutter` must be a table")),
    };
    let (gutter, gutter_style, gutter_spins) = gutter
        .map_or((None, SpanStyle::Default, false), |(text, style, spins)| {
            (Some(text), style, spins)
        });
    Ok(TranscriptGroup {
        id,
        first,
        last,
        body: buf.take(),
        gutter,
        gutter_style,
        gutter_spins,
        live: table.opt_bool("live").unwrap_or(false),
    })
}

fn invalid_item(view: &str, why: &str) -> String {
    INVALID_ITEM_ERR
        .replace("{view}", view)
        .replace("{why}", why)
}

/// Parses the list `layout` returned and checks it covers exactly
/// `start..end`, in order, without overlaps.
fn items_from_lua(
    value: Value,
    view: &str,
    start: usize,
    end: usize,
) -> LuaResult<Result<Vec<TranscriptItem>, String>> {
    let Value::Table(items) = value else {
        return Ok(Err(INVALID_ITEM_ERR
            .replace("{view}", view)
            .replace("{why}", "`layout` must return a list of items")));
    };
    let mut out = Vec::new();
    let mut ids = HashSet::new();
    let mut expected = start;
    for i in 1..=items.raw_len() {
        let item: Table = items
            .raw_get(i)
            .map_err(|_| mlua::Error::runtime(invalid_item(view, "every item must be a table")))?;
        let Ok(kind) = item.get::<String>("kind") else {
            return Ok(Err(invalid_item(view, "every item needs a `kind`")));
        };
        let parsed = match kind.as_str() {
            KIND_MESSAGE => {
                let Ok(index) = item.get::<usize>("index") else {
                    return Ok(Err(invalid_item(view, "a message needs a numeric `index`")));
                };
                if index != expected || index >= end {
                    return Ok(Err(invalid_item(
                        view,
                        "an item is out of order, repeats a row, or is out of bounds",
                    )));
                }
                TranscriptItem::Message { index }
            }
            KIND_GROUP => {
                let group = match group_from_lua(&item, view, expected, end) {
                    Ok(group) => group,
                    Err(why) => return Ok(Err(why)),
                };
                if !ids.insert(group.id.clone()) {
                    return Ok(Err(invalid_item(view, "a group `id` is repeated")));
                }
                expected = group.last;
                TranscriptItem::Group(group)
            }
            KIND_CUSTOM => {
                return Ok(Err(invalid_item(
                    view,
                    "`custom` items are reserved and not supported yet",
                )));
            }
            _ => return Ok(Err(invalid_item(view, "unknown item kind"))),
        };
        expected += 1;
        out.push(parsed);
    }
    if expected != end {
        return Ok(Err(invalid_item(
            view,
            "the items do not cover every received row",
        )));
    }
    Ok(Ok(out))
}

/// Runs a view's `layout` for the rows the UI sent. The reply is all or
/// nothing: a throw, a timeout, a decline, or an invalid list never leaves a
/// partial transcript.
pub(crate) async fn layout(
    lua: &Lua,
    ctx: TranscriptCtx,
    rows: Arc<Vec<TranscriptRow>>,
) -> TranscriptLayoutReply {
    let view = ctx.view.clone();
    let Some((function, redacted)) = lua.app_data_ref::<TranscriptViewStore>().and_then(|store| {
        store
            .0
            .get(view.as_ref())
            .map(|entry| (entry.layout.clone(), entry.redacted))
    }) else {
        let msg = MISSING_VIEW_ERR.replace("{view}", &view);
        tracing::warn!(view = view.as_ref(), "{msg}");
        return TranscriptLayoutReply::Missing;
    };
    let start = ctx.start;
    let end = start + rows.len();
    let rows_value = match rows_table(lua, rows, redacted) {
        Ok(table) => Value::Table(table),
        Err(e) => {
            return TranscriptLayoutReply::Failed(
                THREW_ERR
                    .replace("{view}", &view)
                    .replace("{error}", &e.to_string()),
            );
        }
    };
    let ctx_value = match ctx_table(lua, &ctx) {
        Ok(table) => Value::Table(table),
        Err(e) => {
            return TranscriptLayoutReply::Failed(
                THREW_ERR
                    .replace("{view}", &view)
                    .replace("{error}", &e.to_string()),
            );
        }
    };
    let call = function.call_async::<Value>((rows_value, ctx_value));
    let answer = timeout(LAYOUT_DEADLINE, call).await;
    let returned = match answer {
        Ok(Ok(value)) => value,
        Ok(Err(e)) => {
            let error = strip_traceback(&e);
            if error.contains(INTERRUPT_DEADLINE_MSG) {
                tracing::warn!(view = view.as_ref(), "transcript view timed out");
                return TranscriptLayoutReply::Failed(TIMED_OUT_ERR.replace("{view}", &view));
            }
            tracing::warn!(view = view.as_ref(), error = %error, "transcript view failed");
            return TranscriptLayoutReply::Failed(
                THREW_ERR
                    .replace("{view}", &view)
                    .replace("{error}", &error),
            );
        }
        Err(_) => {
            tracing::warn!(view = view.as_ref(), "transcript view timed out");
            return TranscriptLayoutReply::Failed(TIMED_OUT_ERR.replace("{view}", &view));
        }
    };
    if returned.is_nil() {
        return TranscriptLayoutReply::Declined;
    }
    match items_from_lua(returned, &view, start, end) {
        Ok(Ok(items)) => TranscriptLayoutReply::Layout(items),
        Ok(Err(why)) => {
            tracing::warn!(
                view = view.as_ref(),
                why,
                "transcript view returned an invalid layout"
            );
            TranscriptLayoutReply::Invalid(why)
        }
        Err(e) => TranscriptLayoutReply::Failed(
            THREW_ERR
                .replace("{view}", &view)
                .replace("{error}", &e.to_string()),
        ),
    }
}

/// Runs a view in a task of its own so `maki.ui.buf` works inside `layout`
/// and the buf store is swept when the call ends. The task carries the layout
/// deadline, so the watchdog can interrupt a provider that never yields and
/// abandonment handles one parked in an await.
pub(crate) async fn run_layout(
    lua: &Lua,
    ctx: TranscriptCtx,
    rows: Arc<Vec<TranscriptRow>>,
) -> TranscriptLayoutReply {
    let view = Arc::clone(&ctx.view);
    let deadline = Some(Instant::now() + LAYOUT_DEADLINE);
    match run_abandonable(lua, CancelToken::none(), deadline, layout(lua, ctx, rows)).await {
        Ok(reply) => reply,
        Err(_) => {
            tracing::warn!(view = view.as_ref(), "transcript view timed out");
            TranscriptLayoutReply::Failed(TIMED_OUT_ERR.replace("{view}", &view))
        }
    }
}

lua_table! {
    extend "maki.api" => pub(crate) fn add_transcript_methods(plugin: Arc<str>, reach: PluginReach, authority: DeclAuthority), DOCS [
        register_transcript_view(plugin, reach, authority),
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use maki_agent::tools::ToolRegistry;
    use maki_providers::plugin::DeclAuthority;
    use test_case::test_case;

    use super::*;
    use crate::PluginHost;
    use crate::api::util::command::UiAction;
    use crate::plugin_permissions::PluginPermissions;
    use crate::test_support::{fire_autocmd, wait_next, wait_reply};

    const VIEW: &str = "quiet";
    const PACKAGE: &str = "acme";
    const INVALID_NAME: &str = "";
    const DOTTED_NAME: &str = "a.b";
    const RAISED: &str = "boom";

    const WIDTH: u16 = 80;
    const REASON: &str = "load";
    const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
    const NO_REPLY: &str = "the transcript layout request never answered";
    const SPIN_VIEW_PLUGIN: &str = "spinview";
    const SPIN_VIEW: &str = "spinview.spin";
    const SAFE_VIEW: &str = "spinview.safe";
    const SPIN_STARTED: &str = "spin started";
    const PROBE_DONE: &str = "probe done";
    const SPINNING_SOURCE: &str = r#"
maki.api.register_transcript_view({
  name = "spin",
  layout = function(rows, ctx)
    local body = maki.ui.buf({ scratch = true })
    body:line("stale")
    maki.ui.flash("spin started")
    while true do end
  end,
})
maki.api.register_transcript_view({
  name = "safe",
  layout = function(rows, ctx)
    local body = maki.ui.buf({ scratch = true })
    body:line("ok")
    return { { kind = "group", id = "safe", first = rows[1].index, last = rows[1].index, body = body } }
  end,
})
maki.api.create_autocmd("Probe", { callback = function()
  maki.ui.flash("probe done")
end })
"#;

    fn row(index: usize, kind: RowKind) -> TranscriptRow {
        TranscriptRow {
            index,
            kind,
            ..TranscriptRow::default()
        }
    }

    fn ctx_for(view: &str, start: usize) -> TranscriptCtx {
        TranscriptCtx {
            view: Arc::from(view),
            start,
            width: WIDTH,
            reason: REASON,
            ..Default::default()
        }
    }

    fn only_group(reply: TranscriptLayoutReply) -> TranscriptGroup {
        let TranscriptLayoutReply::Layout(mut items) = reply else {
            panic!("expected a layout, got {reply:?}");
        };
        assert_eq!(items.len(), 1, "{items:?}");
        let TranscriptItem::Group(group) = items.remove(0) else {
            panic!("expected a group, got {items:?}");
        };
        group
    }

    fn new_host() -> PluginHost {
        PluginHost::new(Arc::new(ToolRegistry::new())).unwrap()
    }

    fn register(name: &str) -> String {
        format!(
            "maki.api.register_transcript_view({{ name = '{name}', layout = function(rows, ctx) return nil end }})\n"
        )
    }

    fn names(host: &PluginHost) -> Vec<String> {
        host.transcript_view_reader()
            .load()
            .names()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_user_init_registers_under_user() {
        let host = new_host();
        host.send_global_init_lua(register(VIEW), None).unwrap();
        assert_eq!(names(&host), [format!("user.{VIEW}")]);
    }

    #[test]
    fn a_package_registers_under_its_name() {
        let host = new_host();
        host.load_source(PACKAGE, &register(VIEW)).unwrap();
        assert_eq!(names(&host), [format!("{PACKAGE}.{VIEW}")]);
    }

    #[test_case(INVALID_NAME ; "empty_name")]
    #[test_case(DOTTED_NAME ; "dotted_name")]
    fn an_invalid_name_is_refused(name: &str) {
        let host = new_host();
        let err = host.load_source(PACKAGE, &register(name)).unwrap_err();
        assert!(err.to_string().contains(INVALID_VIEW_NAME_ERR), "{err}");
        assert!(names(&host).is_empty());
    }

    #[test]
    fn a_duplicate_name_is_refused() {
        let host = new_host();
        let twice = format!("{}{}", register(VIEW), register(VIEW));
        let err = host.load_source(PACKAGE, &twice).unwrap_err();
        assert!(err.to_string().contains("already registered"), "{err}");
        assert!(names(&host).is_empty());
    }

    #[test]
    fn reload_replaces_and_unload_removes() {
        let host = new_host();
        host.load_source(PACKAGE, &register(VIEW)).unwrap();
        host.load_source(PACKAGE, &register(VIEW)).unwrap();
        assert_eq!(names(&host), [format!("{PACKAGE}.{VIEW}")]);
        host.unload(PACKAGE).unwrap();
        assert!(names(&host).is_empty());
    }

    #[test]
    fn a_reserved_prefix_is_refused() {
        let host = new_host();
        let err = host.load_source(MAKI_PREFIX, &register(VIEW)).unwrap_err();
        assert!(err.to_string().contains("reserved"), "{err}");
    }

    #[test]
    fn a_bundled_plugin_registers_under_maki() {
        let host = new_host();
        assert!(
            host.transcript_view_reader().load().names().count() == 0,
            "no views before a builtin loads"
        );
        let source = register(VIEW);
        host.load_source_with_authority(PACKAGE, &source, DeclAuthority::Bundled)
            .unwrap();
        assert_eq!(names(&host), [format!("{MAKI_PREFIX}.{VIEW}")]);
    }

    #[test]
    fn a_raising_layout_is_a_failure() {
        let host = new_host();
        let source = format!(
            "maki.api.register_transcript_view({{ name = '{VIEW}', layout = function() error('{RAISED}') end }})\n"
        );
        host.load_source(PACKAGE, &source).unwrap();
        let reply = host
            .layout_for_test(format!("{PACKAGE}.{VIEW}"), 1, 1)
            .unwrap();
        assert!(
            matches!(reply, TranscriptLayoutReply::Failed(_)),
            "{reply:?}"
        );
        assert!(reply.error().unwrap().contains(RAISED));
    }

    #[test]
    fn a_missing_view_is_reported() {
        let host = new_host();
        let reply = host.layout_for_test("user.ghost".into(), 1, 1).unwrap();
        assert_eq!(reply, TranscriptLayoutReply::Missing);
    }

    #[test]
    fn a_nil_layout_declines() {
        let host = new_host();
        host.load_source(PACKAGE, &register(VIEW)).unwrap();
        let reply = host
            .layout_for_test(format!("{PACKAGE}.{VIEW}"), 1, 1)
            .unwrap();
        assert_eq!(reply, TranscriptLayoutReply::Declined);
    }

    #[test]
    fn a_valid_group_is_accepted_and_snapshotted() {
        let host = new_host();
        let source = format!(
            "maki.api.register_transcript_view({{ name = '{VIEW}', layout = function(rows, ctx)\n\
               local body = maki.ui.buf({{ scratch = true }})\n\
               body:line('2 tools')\n\
               return {{ {{ kind = 'group', id = 'run', first = rows[1].index, last = rows[#rows].index, body = body, gutter = {{ text = '.', style = 'tool_success' }} }} }}\n\
             end }})\n"
        );
        host.load_source(PACKAGE, &source).unwrap();
        let reply = host
            .layout_for_test(format!("{PACKAGE}.{VIEW}"), 1, 1)
            .unwrap();
        let TranscriptLayoutReply::Layout(items) = reply else {
            panic!("{reply:?}");
        };
        let [TranscriptItem::Group(group)] = items.as_slice() else {
            panic!("{items:?}");
        };
        assert_eq!(group.id, "run");
        assert_eq!((group.first, group.last), (1, 1));
        assert_eq!(group.body.first_line_text(), "2 tools");
        assert_eq!(group.gutter.as_deref(), Some("."));
        assert_eq!(group.gutter_style, SpanStyle::Named("tool_success".into()));
    }

    #[test_case("return { { kind = 'message', index = 2 } }" ; "missing_a_row")]
    #[test_case("return { { kind = 'message', index = 1 }, { kind = 'message', index = 1 } }" ; "repeating_a_row")]
    #[test_case("return { { kind = 'custom' } }" ; "reserved_custom")]
    #[test_case("return { { kind = 'message' } }" ; "missing_index")]
    fn an_invalid_layout_is_rejected(source: &str) {
        let host = new_host();
        let source = format!(
            "maki.api.register_transcript_view({{ name = '{VIEW}', layout = function(rows, ctx) {source} end }})\n"
        );
        host.load_source(PACKAGE, &source).unwrap();
        let reply = host
            .layout_for_test(format!("{PACKAGE}.{VIEW}"), 1, 2)
            .unwrap();
        assert!(
            matches!(reply, TranscriptLayoutReply::Invalid(_)),
            "{reply:?}"
        );
    }

    #[test]
    fn a_view_registers_without_session_read() {
        let host = new_host();
        host.load_source_with_permissions(PACKAGE, &register(VIEW), PluginPermissions::denied())
            .unwrap();
        assert_eq!(names(&host), [format!("{PACKAGE}.{VIEW}")]);
        let reply = host
            .layout_for_test(format!("{PACKAGE}.{VIEW}"), 1, 1)
            .unwrap();
        assert_eq!(reply, TranscriptLayoutReply::Declined);
    }

    #[test]
    fn a_slow_layout_times_out() {
        let host = new_host();
        let source = format!(
            "maki.api.register_transcript_view({{ name = '{VIEW}', layout = function() while true do maki.async.sleep(0) end end }})\n"
        );
        host.load_source(PACKAGE, &source).unwrap();
        let reply = host
            .layout_for_test(format!("{PACKAGE}.{VIEW}"), 1, 1)
            .unwrap();
        let TranscriptLayoutReply::Failed(why) = reply else {
            panic!("{reply:?}");
        };
        assert!(why.contains("deadline"), "{why}");
    }

    #[test]
    fn rows_are_lazy_and_indexed_by_absolute_position() {
        let lua = Lua::new();
        let rows = Arc::new(vec![
            TranscriptRow {
                index: 4,
                kind: RowKind::Tool,
                tool: Some(Arc::from("bash")),
                running: true,
                ..TranscriptRow::default()
            },
            TranscriptRow {
                index: 5,
                kind: RowKind::Thinking,
                ..TranscriptRow::default()
            },
        ]);
        let table = rows_table(&lua, rows, false).unwrap();
        let row: Table = lua
            .load("local rows = ...; local row = rows[1]; return row")
            .call(&table)
            .unwrap();
        assert_eq!(row.get::<usize>("index").unwrap(), 4);
        assert_eq!(row.get::<String>("kind").unwrap(), "tool");
        assert_eq!(row.get::<String>("tool").unwrap(), "bash");
        assert!(row.get::<bool>("running").unwrap());
        let raw: Value = lua
            .load("local rows = ...; return rawget(rows, 2)")
            .call(&table)
            .unwrap();
        assert!(raw.is_nil(), "an unread row was materialized eagerly");
        let len: usize = lua
            .load("local rows = ...; return #rows")
            .call(table)
            .unwrap();
        assert_eq!(len, 2);
    }

    #[test]
    fn redaction_withholds_content_fields() {
        let lua = Lua::new();
        let row = TranscriptRow {
            index: 1,
            kind: RowKind::Tool,
            tool: Some(Arc::from("bash")),
            header: Some("run".into()),
            command: Some("ls".into()),
            path: Some("/tmp".into()),
            diff: Some((1, 2)),
            instructions: Arc::from([Arc::from("AGENTS.md")]),
            lines: Some(3),
            progress_update: true,
            ..TranscriptRow::default()
        };
        let plain = row_to_lua(&lua, &row, true).unwrap();
        assert!(plain.get::<Value>("header").unwrap().is_nil());
        assert!(plain.get::<Value>("command").unwrap().is_nil());
        assert!(plain.get::<Value>("path").unwrap().is_nil());
        assert!(plain.get::<Value>("diff").unwrap().is_nil());
        assert!(plain.get::<Value>("instructions").unwrap().is_nil());
        assert!(plain.get::<bool>("progress_update").unwrap());
        assert_eq!(plain.get::<usize>("lines").unwrap(), 3);
        let full = row_to_lua(&lua, &row, false).unwrap();
        assert_eq!(full.get::<String>("command").unwrap(), "ls");
    }

    #[test]
    fn repeated_reads_reuse_materialized_row_tables() {
        let lua = Lua::new();
        let rows = Arc::new(vec![row(1, RowKind::Tool), row(2, RowKind::Thinking)]);
        let table = rows_table(&lua, Arc::clone(&rows), false).unwrap();
        let same: bool = lua
            .load("local rows = ...; local first = rows[1]; return rawequal(first, rows[1])")
            .call(&table)
            .unwrap();
        assert!(same, "repeated reads rebuilt the row table");
        let cached: bool = lua
            .load("local rows = ...; return rawequal(rawget(rows, 1), rows[1])")
            .call(&table)
            .unwrap();
        assert!(cached, "the materialized row table was not cached");

        let first_row: Table = lua
            .load("local rows = ...; return rows[1]")
            .call(&table)
            .unwrap();
        let fresh = rows_table(&lua, rows, false).unwrap();
        let shared: bool = lua
            .load("local first, fresh = ...; return rawequal(first, fresh[1])")
            .call((first_row, fresh))
            .unwrap();
        assert!(!shared, "a fresh layout call reused an earlier row table");
    }

    #[test]
    fn tail_only_access_stays_lazy_and_grows_with_touched_rows() {
        let lua = Lua::new();
        let rows = Arc::new(vec![
            row(1, RowKind::User),
            row(2, RowKind::Assistant),
            row(3, RowKind::Tool),
        ]);
        let table = rows_table(&lua, rows, false).unwrap();
        let tail: bool = lua
            .load("local rows = ...; local last = rows[3]; return rawget(rows, 1) == nil and rawget(rows, 2) == nil and rawget(rows, 3) ~= nil")
            .call(&table)
            .unwrap();
        assert!(tail, "reading the tail materialized earlier rows");
        let middle: bool = lua
            .load("local rows = ...; local row = rows[2]; return rawget(rows, 1) == nil and rawget(rows, 2) ~= nil and rawget(rows, 3) ~= nil")
            .call(&table)
            .unwrap();
        assert!(middle);
        let len: usize = lua
            .load("local rows = ...; return #rows")
            .call(table)
            .unwrap();
        assert_eq!(len, 3);
    }

    #[test]
    fn a_spinning_layout_is_interrupted_and_queued_requests_run() {
        let mut host = new_host();
        let mut ui = host.take_ui_action_rx().unwrap();
        host.load_source(SPIN_VIEW_PLUGIN, SPINNING_SOURCE).unwrap();
        let spin_rx = host.event_handle().request_transcript_layout(
            ctx_for(SPIN_VIEW, 1),
            Arc::new(vec![row(1, RowKind::Tool)]),
        );
        let Some(UiAction::Flash(started)) = wait_next(&mut ui, REQUEST_TIMEOUT) else {
            panic!("the spinning layout never started");
        };
        assert_eq!(started, SPIN_STARTED);

        fire_autocmd(&host.event_handle(), "Probe", serde_json::Value::Null);
        let safe_rx = host.event_handle().request_transcript_layout(
            ctx_for(SAFE_VIEW, 1),
            Arc::new(vec![row(1, RowKind::Tool)]),
        );

        let reply = wait_reply(spin_rx, REQUEST_TIMEOUT).expect(NO_REPLY);
        assert_eq!(
            reply,
            TranscriptLayoutReply::Failed(TIMED_OUT_ERR.replace("{view}", SPIN_VIEW))
        );
        let safe = wait_reply(safe_rx, REQUEST_TIMEOUT).expect(NO_REPLY);
        assert_eq!(only_group(safe).body.text(), "ok");
        let Some(UiAction::Flash(done)) = wait_next(&mut ui, REQUEST_TIMEOUT) else {
            panic!("the queued autocmd never ran");
        };
        assert_eq!(done, PROBE_DONE);
    }
}
