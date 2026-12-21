use std::collections::VecDeque;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use maki_agent::diff::{DiffHunk, DiffLine, compute_hunks};
use maki_agent::{
    PromptDiffBlock, PromptRange, PromptToolFacts, SnapshotLine, SnapshotSpan, SpanStyle,
};
use mlua::Lua;
use serde_json::Value;

use crate::api::ui::diff;
use crate::permission_view::PermissionPromptViewRequest;

pub(crate) const PREVIEW_MAX_LINES: usize = 200;
pub(crate) const PREVIEW_MAX_BYTES: usize = 16 * 1024;
pub(crate) const PREVIEW_CACHE_ENTRIES: usize = 8;
const PREVIEW_READ_MAX_BYTES: usize = 256 * 1024;
const STYLE_LINE_NR: &str = "diff_line_nr";
const PATH_KEYS: [&str; 3] = ["path", "file_path", "filePath"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewKey {
    request_id: String,
    request_revision: u64,
    tool: String,
    content_hash: u64,
}

impl PreviewKey {
    pub(crate) fn new(req: &PermissionPromptViewRequest) -> Self {
        Self {
            request_id: req.tool_id.clone(),
            request_revision: req.request_revision,
            tool: req.tool.clone(),
            content_hash: content_hash(&req.input, &req.facts),
        }
    }
}

fn content_hash(input: &Value, facts: &PromptToolFacts) -> u64 {
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(input)
        .unwrap_or_default()
        .hash(&mut hasher);
    serde_json::to_string(facts)
        .unwrap_or_default()
        .hash(&mut hasher);
    hasher.finish()
}

#[derive(Debug, Default)]
pub(crate) struct PreviewCache {
    entries: VecDeque<(PreviewKey, Option<PreviewSnapshot>)>,
}

impl PreviewCache {
    fn get(&mut self, key: &PreviewKey) -> Option<Option<PreviewSnapshot>> {
        let position = self.entries.iter().position(|(entry, _)| entry == key)?;
        let entry = self.entries.remove(position)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    fn insert(&mut self, key: PreviewKey, value: Option<PreviewSnapshot>) {
        if let Some(position) = self.entries.iter().position(|(entry, _)| *entry == key) {
            self.entries.remove(position);
        }
        self.entries.push_back((key, value));
        while self.entries.len() > PREVIEW_CACHE_ENTRIES {
            self.entries.pop_front();
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

pub(crate) fn cache_get(lua: &Lua, key: &PreviewKey) -> Option<Option<PreviewSnapshot>> {
    if lua.app_data_ref::<PreviewCache>().is_none() {
        lua.set_app_data(PreviewCache::default());
    }
    lua.app_data_mut::<PreviewCache>()
        .and_then(|mut cache| cache.get(key))
}

pub(crate) fn cache_store(lua: &Lua, key: PreviewKey, value: Option<PreviewSnapshot>) {
    if lua.app_data_ref::<PreviewCache>().is_none() {
        lua.set_app_data(PreviewCache::default());
    }
    if let Some(mut cache) = lua.app_data_mut::<PreviewCache>() {
        cache.insert(key, value);
    }
}

#[derive(Debug)]
pub(crate) enum PreviewError {
    Missing,
    Failed(String),
}

impl PreviewError {
    fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PreviewContext {
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PreviewSnapshot {
    pub kind: &'static str,
    pub path: String,
    pub truncated: bool,
    pub lines: Vec<SnapshotLine>,
    pub hunks: Vec<DiffHunk>,
    pub context: Option<PreviewContext>,
}

struct PreviewInput {
    kind: &'static str,
    path: String,
    resolved: PathBuf,
    ranges: Vec<PromptRange>,
    diffs: Vec<PromptDiffBlock>,
    content: Option<String>,
    append: bool,
}

impl PreviewInput {
    fn from_request(req: &PermissionPromptViewRequest) -> Option<Self> {
        let kind = preview_kind(&req.tool)?;
        let path = request_path(req)?;
        let resolved = resolve_path(&path)?;
        let content = req.facts.content.clone().or_else(|| {
            req.input
                .get("content")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        let append = req
            .facts
            .append
            .or_else(|| req.input.get("append").and_then(Value::as_bool))
            .unwrap_or(false);
        Some(Self {
            kind,
            path: path.clone(),
            resolved,
            ranges: request_ranges(req),
            diffs: request_diffs(req, Some(&path)),
            content,
            append,
        })
    }
}

fn request_ranges(req: &PermissionPromptViewRequest) -> Vec<PromptRange> {
    if !req.facts.ranges.is_empty() {
        return req.facts.ranges.clone();
    }
    let object = req.input.as_object();
    let mut ranges = Vec::new();
    if let Some(offset) = object.and_then(|o| o.get("offset")).and_then(Value::as_i64) {
        let limit = object.and_then(|o| o.get("limit")).and_then(Value::as_i64);
        let start = u64::try_from(offset).ok();
        let end = limit
            .and_then(|limit| u64::try_from(limit).ok())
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
    ) {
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
    ranges
}

fn request_diffs(req: &PermissionPromptViewRequest, path: Option<&str>) -> Vec<PromptDiffBlock> {
    if !req.facts.diffs.is_empty() {
        return req.facts.diffs.clone();
    }
    let diff_from = |value: &Value| -> Option<PromptDiffBlock> {
        let object = value.as_object()?;
        let text = |keys: &[&str]| -> Option<&str> {
            keys.iter()
                .find_map(|key| object.get(*key).and_then(Value::as_str))
        };
        let old = text(&["old_string", "old"]).or_else(|| text(&["expect"]));
        let new = text(&["new_string", "new"]);
        if old.is_none() && new.is_none() {
            return None;
        }
        Some(PromptDiffBlock {
            old: old.unwrap_or("").to_owned(),
            new: new.unwrap_or("").to_owned(),
            path: path.map(str::to_owned),
        })
    };
    if let Some(edits) = req.input.get("edits").and_then(Value::as_array) {
        edits.iter().filter_map(diff_from).collect()
    } else {
        diff_from(&req.input).into_iter().collect()
    }
}

pub(crate) fn preview_kind(tool: &str) -> Option<&'static str> {
    match tool {
        "edit" | "multiedit" | "edit_lines" | "insert_lines" => Some("edit"),
        "write" => Some("write"),
        "read" => Some("read"),
        _ => None,
    }
}

fn request_path(req: &PermissionPromptViewRequest) -> Option<String> {
    req.facts
        .paths
        .first()
        .cloned()
        .or_else(|| input_string(&req.input, &PATH_KEYS))
}

fn input_string(input: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        input
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    })
}

fn resolve_path(raw: &str) -> Option<PathBuf> {
    let path = maki_storage::paths::expand_tilde(Path::new(raw));
    if path.is_absolute() {
        return Some(path);
    }
    std::env::current_dir().ok().map(|cwd| cwd.join(path))
}

pub(crate) async fn precompute(
    lua: &Lua,
    req: &PermissionPromptViewRequest,
) -> Option<PreviewSnapshot> {
    let key = PreviewKey::new(req);
    if let Some(cached) = cache_get(lua, &key) {
        return cached;
    }
    let input = PreviewInput::from_request(req)?;
    let value = load(input).await;
    cache_store(lua, key, value.clone());
    value
}

async fn load(input: PreviewInput) -> Option<PreviewSnapshot> {
    let kind = input.kind;
    let path = input.path.clone();
    match tokio::task::spawn_blocking(move || build_preview(&input)).await {
        Ok(Ok(preview)) => Some(preview),
        Ok(Err(PreviewError::Missing)) => {
            tracing::debug!(tool = kind, path = %path, "permission prompt preview omitted");
            None
        }
        Ok(Err(PreviewError::Failed(error))) => {
            tracing::warn!(tool = kind, path = %path, error = %error, "permission prompt preview omitted");
            None
        }
        Err(error) => {
            tracing::warn!(tool = kind, path = %path, error = %error, "permission prompt preview task failed");
            None
        }
    }
}

fn build_preview(input: &PreviewInput) -> Result<PreviewSnapshot, PreviewError> {
    match input.kind {
        "edit" => build_edit(input),
        "write" => build_write(input),
        "read" => build_read(input),
        _ => Err(PreviewError::failed("unsupported preview kind")),
    }
}

fn read_limited(path: &Path) -> Result<(String, bool), PreviewError> {
    let file = File::open(path).map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            PreviewError::Missing
        } else {
            PreviewError::failed(format!("open failed: {error}"))
        }
    })?;
    let mut bytes = Vec::new();
    file.take((PREVIEW_READ_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| PreviewError::failed(format!("read failed: {error}")))?;
    let limited = bytes.len() > PREVIEW_READ_MAX_BYTES;
    if limited {
        bytes.truncate(PREVIEW_READ_MAX_BYTES);
    }
    let text = if limited {
        match std::str::from_utf8(&bytes) {
            Ok(text) => text.to_owned(),
            Err(error) if error.error_len().is_none() => {
                std::str::from_utf8(&bytes[..error.valid_up_to()])
                    .map_err(|_| PreviewError::failed("file is not valid UTF-8"))?
                    .to_owned()
            }
            Err(_) => return Err(PreviewError::failed("file is not valid UTF-8")),
        }
    } else {
        String::from_utf8(bytes).map_err(|_| PreviewError::failed("file is not valid UTF-8"))?
    };
    Ok((text, limited))
}

fn build_edit(input: &PreviewInput) -> Result<PreviewSnapshot, PreviewError> {
    let (file, file_truncated) = read_limited(&input.resolved)?;
    let mut after = file.clone();
    let mut applied = !input.diffs.is_empty();
    for block in &input.diffs {
        if block.old.is_empty() {
            applied = false;
            break;
        }
        match after.find(&block.old) {
            Some(position) => {
                after.replace_range(position..position + block.old.len(), &block.new);
            }
            None => {
                applied = false;
                break;
            }
        }
    }
    let base_line = input
        .ranges
        .first()
        .and_then(|range| range.start)
        .unwrap_or(1) as usize;
    let hunks = if applied {
        compute_hunks(&file, &after)
    } else {
        fallback_hunks(&input.diffs, base_line)
    };
    Ok(diff_snapshot("edit", &input.path, hunks, file_truncated))
}

fn fallback_hunks(diffs: &[PromptDiffBlock], base_line: usize) -> Vec<DiffHunk> {
    let mut hunks = Vec::new();
    for block in diffs {
        for mut hunk in compute_hunks(&block.old, &block.new) {
            let offset = base_line.saturating_sub(1);
            hunk.before_start = hunk.before_start.saturating_add(offset);
            hunk.after_start = hunk.after_start.saturating_add(offset);
            hunks.push(hunk);
        }
    }
    hunks
}

fn build_write(input: &PreviewInput) -> Result<PreviewSnapshot, PreviewError> {
    let content = input.content.clone().unwrap_or_default();
    let (before, file_truncated) = match read_limited(&input.resolved) {
        Ok((existing, limited)) => (existing, limited),
        Err(PreviewError::Missing) => (String::new(), false),
        Err(error) => return Err(error),
    };
    let after = if input.append {
        let mut combined = before.clone();
        combined.push_str(&content);
        combined
    } else {
        content
    };
    let hunks = compute_hunks(&before, &after);
    Ok(diff_snapshot("write", &input.path, hunks, file_truncated))
}

fn diff_snapshot(
    kind: &'static str,
    path: &str,
    hunks: Vec<DiffHunk>,
    file_truncated: bool,
) -> PreviewSnapshot {
    let (hunks, hunks_truncated) = cap_hunks(hunks, PREVIEW_MAX_LINES);
    let (lines, total) = diff::render_hunks_lines(&hunks, true, PREVIEW_MAX_LINES);
    let lines_truncated = total > PREVIEW_MAX_LINES;
    let (lines, bytes_truncated) = cap_snapshot_lines(lines);
    PreviewSnapshot {
        kind,
        path: path.to_owned(),
        truncated: file_truncated || hunks_truncated || lines_truncated || bytes_truncated,
        lines,
        hunks,
        context: None,
    }
}

fn diff_line_bytes(line: &DiffLine) -> usize {
    match line {
        DiffLine::Unchanged(text) => text.len(),
        DiffLine::Removed(spans) | DiffLine::Added(spans) => {
            spans.iter().map(|span| span.text.len()).sum()
        }
    }
}

fn cap_hunks(hunks: Vec<DiffHunk>, max_lines: usize) -> (Vec<DiffHunk>, bool) {
    let mut out = Vec::new();
    let mut remaining = max_lines;
    let mut bytes_remaining = PREVIEW_MAX_BYTES;
    let mut truncated = false;
    for hunk in hunks {
        if remaining == 0 {
            truncated = true;
            break;
        }
        let mut lines = Vec::new();
        for line in hunk.lines {
            let bytes = diff_line_bytes(&line);
            if remaining == 0 || bytes > bytes_remaining {
                truncated = true;
                break;
            }
            bytes_remaining -= bytes;
            remaining -= 1;
            lines.push(line);
        }
        if !lines.is_empty() {
            out.push(DiffHunk {
                before_start: hunk.before_start,
                after_start: hunk.after_start,
                lines,
            });
        }
        if truncated {
            break;
        }
    }
    (out, truncated)
}

fn build_read(input: &PreviewInput) -> Result<PreviewSnapshot, PreviewError> {
    let (file, file_truncated) = read_limited(&input.resolved)?;
    let source_lines: Vec<&str> = file.lines().collect();
    let total_lines = source_lines.len();
    let range = input.ranges.first();
    let start_line = range
        .and_then(|range| range.start)
        .map(|start| start.max(1) as usize)
        .unwrap_or(1);
    let requested_end = range.and_then(|range| range.end).map(|end| end as usize);
    let end_limit =
        requested_end.unwrap_or_else(|| start_line.saturating_add(PREVIEW_MAX_LINES - 1));
    let capped_end = end_limit.min(start_line.saturating_add(PREVIEW_MAX_LINES - 1));
    let mut lines = Vec::new();
    if start_line <= total_lines {
        let last = capped_end.min(total_lines);
        let max_nr = last.max(start_line);
        let width = max_nr.max(1).ilog10() as usize + 1;
        for (index, text) in source_lines
            .iter()
            .enumerate()
            .skip(start_line - 1)
            .take(last.saturating_sub(start_line) + 1)
        {
            let nr = index + 1;
            lines.push(SnapshotLine {
                spans: vec![
                    SnapshotSpan {
                        text: format!("{nr:>width$} "),
                        style: SpanStyle::Named(STYLE_LINE_NR.into()),
                    },
                    SnapshotSpan {
                        text: (*text).to_owned(),
                        style: SpanStyle::Default,
                    },
                ],
            });
        }
    }
    let range_truncated =
        requested_end.is_none_or(|end| end > capped_end) && total_lines > capped_end;
    let (lines, bytes_truncated) = cap_snapshot_lines(lines);
    let kept = lines.len();
    let end_line = if kept == 0 {
        start_line.saturating_sub(1)
    } else {
        start_line + kept - 1
    };
    Ok(PreviewSnapshot {
        kind: "read",
        path: input.path.clone(),
        truncated: file_truncated || range_truncated || bytes_truncated,
        lines,
        hunks: Vec::new(),
        context: Some(PreviewContext {
            start_line,
            end_line,
            total_lines,
        }),
    })
}

fn cap_snapshot_lines(lines: Vec<SnapshotLine>) -> (Vec<SnapshotLine>, bool) {
    let mut out = Vec::new();
    let mut bytes = 0usize;
    let mut truncated = false;
    for line in lines {
        if out.len() >= PREVIEW_MAX_LINES {
            truncated = true;
            break;
        }
        let line_bytes: usize = line.spans.iter().map(|span| span.text.len()).sum();
        if bytes + line_bytes <= PREVIEW_MAX_BYTES {
            bytes += line_bytes;
            out.push(line);
            continue;
        }
        truncated = true;
        if out.is_empty() {
            let budget = PREVIEW_MAX_BYTES;
            let mut used = 0usize;
            let mut spans = Vec::new();
            for span in line.spans {
                if used >= budget {
                    break;
                }
                let remaining = budget - used;
                let text = truncate_utf8(&span.text, remaining);
                used += text.len();
                spans.push(SnapshotSpan {
                    text,
                    style: span.style,
                });
            }
            out.push(SnapshotLine { spans });
        }
        break;
    }
    (out, truncated)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_key_tracks_identity_revision_tool_and_input() {
        let base = test_request();
        let key = PreviewKey::new(&base);
        assert_eq!(key, PreviewKey::new(&base));

        let mut new_revision = base.clone();
        new_revision.request_revision += 1;
        assert_ne!(key, PreviewKey::new(&new_revision));

        let mut new_input = base.clone();
        new_input.input = serde_json::json!({"path": "/tmp/b.txt"});
        assert_ne!(key, PreviewKey::new(&new_input));

        let mut new_id = base;
        new_id.tool_id = "call-2".into();
        assert_ne!(key, PreviewKey::new(&new_id));
    }

    #[test]
    fn cache_is_bounded_and_evicts_oldest() {
        let mut cache = PreviewCache::default();
        for i in 0..PREVIEW_CACHE_ENTRIES + 3 {
            let mut req = test_request();
            req.tool_id = format!("call-{i}");
            cache.insert(PreviewKey::new(&req), None);
        }
        assert_eq!(cache.len(), PREVIEW_CACHE_ENTRIES);
        let oldest = PreviewKey::new(&test_request());
        assert!(cache.get(&oldest).is_none());
    }

    #[test]
    fn snapshot_line_cap_bounds_lines_and_bytes() {
        let many: Vec<SnapshotLine> = (0..PREVIEW_MAX_LINES + 10)
            .map(|i| SnapshotLine::plain(format!("line {i}")))
            .collect();
        let (lines, truncated) = cap_snapshot_lines(many);
        assert!(truncated);
        assert_eq!(lines.len(), PREVIEW_MAX_LINES);

        let huge = vec![SnapshotLine::plain("x".repeat(PREVIEW_MAX_BYTES + 100))];
        let (lines, truncated) = cap_snapshot_lines(huge);
        assert!(truncated);
        assert_eq!(lines.len(), 1);
        let bytes: usize = lines[0].spans.iter().map(|span| span.text.len()).sum();
        assert_eq!(bytes, PREVIEW_MAX_BYTES);
    }

    fn test_request() -> PermissionPromptViewRequest {
        PermissionPromptViewRequest {
            generation: 1,
            tool: "read".into(),
            tool_id: "call-1".into(),
            input: serde_json::json!({"path": "/tmp/a.txt"}),
            scopes: vec!["/tmp/a.txt".into()],
            allow_scopes: vec![],
            reason: None,
            subagent_id: None,
            task_id: None,
            session_id: "s".into(),
            queued: 0,
            project_answers: "",
            project_trusted: false,
            scope_rules: vec![],
            facts: PromptToolFacts {
                paths: vec!["/tmp/a.txt".into()],
                ..Default::default()
            },
            bash: None,
            cause: None,
            causes: vec![],
            display: None,
            preview: None,
            highlight: None,
            reason_is_content: false,
            request_revision: 1,
            layer_revision: 0,
            permission_revision: 0,
            width: 80,
            available_rows: 20,
            expanded: false,
            layout_reason: crate::permission_view::PermissionViewReason::Open,
            theme_generation: 0,
            builtin_body: vec![],
        }
    }
}
