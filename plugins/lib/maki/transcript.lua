--!strict
-- The bundled compact transcript view: runs of thinking and tool calls fold
-- into one summary, and a background task's result notice closes the run it
-- follows. Kept beside the plugin rather than inside it so a user's view can
-- reuse the counting and label rules.
local Transcript = {}

local QUESTION_TOOL = "question"
local TASK_TOOL = "task"
local BASH_TOOL = "bash"
local EDIT_TOOLS = {
  write = true,
  edit = true,
  multiedit = true,
  edit_lines = true,
  insert_lines = true,
}
local EXPANDED_MARK = "− "
local SUCCESS_MARK = "● "
local FAILED_MARK = "● "
local SPINNER_MARK = "· "
local MARK_STYLE = "tool_success"
local FAILED_STYLE = "tool_error"
local EXPANDED_STYLE = "tool_dim"
local SPINNER_STYLE = "spinner"
local DETAIL_SEPARATOR = " · "
local ELLIPSIS = "…"
-- Columns of detail text a row that also carries counts has to keep, or the
-- counts make way for the activity.
local MIN_DETAIL_COLS = 10
local RUN_ID_PREFIX = "run:"
local SPACE = " "

local function width(text: string): number
  return utf8.len(text) or #text
end

local function one_line(text: string?): string
  if not text then
    return ""
  end
  local first = text:match("^[^\n]*") or ""
  return (first:gsub("%s+", " "))
end

local function cut_to(text: string, columns: number): string
  local finish = utf8.offset(text, columns + 1)
  if not finish then
    return text
  end
  return text:sub(1, finish - 1)
end

local function count_label(out: string, count: number, one: string, many: string): string
  if count == 0 then
    return out
  end
  if out ~= "" then
    out = out .. ", "
  end
  return out .. count .. SPACE .. (count == 1 and one or many)
end

function Transcript.is_foldable(row): boolean
  if row.kind == "thinking" then
    return true
  end
  if row.kind ~= "tool" then
    return false
  end
  if row.tool == QUESTION_TOOL then
    return false
  end
  return not (row.background and row.tool == TASK_TOOL)
end

function Transcript.is_task_notice(row): boolean
  return row.kind == "notice" and row.task_end ~= nil
end

local function add_count(counts, tool)
  if tool == BASH_TOOL then
    counts.commands = counts.commands + 1
  elseif EDIT_TOOLS[tool] then
    counts.edits = counts.edits + 1
  elseif tool == "read" then
    counts.reads = counts.reads + 1
  else
    counts.tools = counts.tools + 1
  end
end

local function entry(row)
  local running = row.running
  if row.background then
    running = row.running
  end
  return {
    row = row,
    running = running,
    failed = row.failed,
  }
end

local function summarize(rows: { any }, first: number, last: number): any
  local summary = {
    commands = 0,
    edits = 0,
    thoughts = 0,
    reads = 0,
    tools = 0,
    instructions = 0,
    finished = 0,
    running = 0,
    failed = false,
    last_busy = nil,
    usage = nil,
    live_thought = false,
  }
  local paths = {}
  for i = first, last do
    local row = rows[i]
    if row.kind == "thinking" then
      summary.thoughts = summary.thoughts + 1
    elseif row.kind == "tool" then
      for _, path in ipairs(row.instructions or {}) do
        paths[path] = true
      end
      local moved = entry(row)
      if moved.running then
        summary.running = summary.running + 1
        summary.last_busy = row
      else
        summary.finished = summary.finished + 1
        if moved.failed then
          summary.failed = true
        end
        add_count(summary, row.tool)
      end
    end
    if row.usage then
      summary.usage = row.usage
    end
  end
  for _ in pairs(paths) do
    summary.instructions = summary.instructions + 1
  end
  summary.finished = summary.finished + summary.thoughts
  return summary
end

function Transcript.category_text(summary): string
  local out = ""
  out = count_label(out, summary.commands, "command", "commands")
  out = count_label(out, summary.edits, "edit", "edits")
  out = count_label(out, summary.thoughts, "thought", "thoughts")
  out = count_label(out, summary.reads, "read", "reads")
  out = count_label(out, summary.tools, "tool", "tools")
  out = count_label(out, summary.instructions, "instruction", "instructions")
  return out
end

local function live_detail(summary): any
  local row = summary.last_busy
  if not row then
    return nil
  end
  local tool = row.tool or "?"
  local others = summary.running - 1
  local prefix = tool .. "> "
  local bare = nil
  if others > 0 then
    prefix = tool .. " (+" .. others .. ")> "
    bare = tool .. "> "
  end
  local text = one_line(row.header)
  if tool == BASH_TOOL and row.command then
    text = one_line(row.command)
  end
  return { prefix = prefix, bare = bare, text = text }
end

local function detail_spans(detail, budget, prefix_style, text_style)
  local prefix = detail.prefix
  if width(prefix) + MIN_DETAIL_COLS > budget then
    if not detail.bare or width(detail.bare) + MIN_DETAIL_COLS > budget then
      return nil
    end
    prefix = detail.bare
  end
  return { { prefix, prefix_style }, { detail.text, text_style } }
end

local function fits(spans, budget): boolean
  local total = 0
  for _, span in ipairs(spans) do
    total = total + width(span[1])
  end
  return total <= budget
end

local function fit(spans, budget: number)
  local out = {}
  local used = 0
  for _, span in ipairs(spans) do
    local text = span[1]
    local remaining = budget - used
    if width(text) <= remaining then
      out[#out + 1] = span
      used = used + width(text)
    else
      local room = remaining - 1
      if room > 0 then
        out[#out + 1] = { cut_to(text, room) .. ELLIPSIS, span[2] }
      end
      return out
    end
  end
  return out
end

local function body_spans(summary, expanded, budget)
  local counts = Transcript.category_text(summary)
  local detail = nil
  if not expanded then
    detail = live_detail(summary)
  end
  if not detail then
    return { { counts, "tool" } }
  end
  local prefix_style, text_style = "tool", "tool_dim"
  local shared = nil
  if counts ~= "" then
    local rest = budget - width(counts) - width(DETAIL_SEPARATOR)
    if rest > 0 then
      shared = detail_spans(detail, rest, prefix_style, text_style)
    end
  end
  if not shared then
    return detail_spans(detail, budget, prefix_style, text_style) or {}
  end
  local out = { { counts, prefix_style }, { DETAIL_SEPARATOR, prefix_style } }
  for _, span in ipairs(shared) do
    out[#out + 1] = span
  end
  return out
end

local function gutter(summary, expanded)
  if expanded then
    return { EXPANDED_MARK, EXPANDED_STYLE, false }
  end
  if summary.failed then
    return { FAILED_MARK, FAILED_STYLE, false }
  end
  if summary.running > 0 or summary.live_thought then
    return { SPINNER_MARK, SPINNER_STYLE, true }
  end
  return { SUCCESS_MARK, MARK_STYLE, false }
end

local function summary_line(summary, expanded, ctx)
  local usage = summary.usage
  local budget = ctx.width
  if usage then
    budget = budget - width(usage) - 2
  end
  local spans = fit(body_spans(summary, expanded, budget), budget)
  local used = 0
  for _, span in ipairs(spans) do
    used = used + width(span[1])
  end
  if usage then
    local pad = ctx.width - used - width(usage) - 1
    if pad > 0 then
      spans[#spans + 1] = { string.rep(SPACE, pad) }
    end
    spans[#spans + 1] = { usage, "tool_dim" }
  end
  return spans
end

local function rows_length(rows): number
  return #rows
end

local function run_at(items, first): any
  return items[#items]
end

local function layout_group(rows, first, last, ctx, live_thought)
  local id = RUN_ID_PREFIX .. tostring(rows[first].index)
  local expanded = ctx.is_expanded and ctx:is_expanded(id) or false
  local summary = summarize(rows, first, last)
  if live_thought then
    summary.thoughts = summary.thoughts + 1
    summary.finished = summary.finished + 1
    summary.live_thought = true
  end
  local mark = gutter(summary, expanded)
  local body = maki.ui.buf({ scratch = true })
  body:set_lines({ summary_line(summary, expanded, ctx) })
  return {
    kind = "group",
    id = id,
    first = rows[first].index,
    last = rows[last].index,
    body = body,
    gutter = { text = mark[1], style = mark[2], spins = mark[3] },
    live = live_thought and not expanded,
  }
end

--- The compact view's `layout`. Groups maximal runs of thinking and tool
--- rows, absorbs task notices that close a run, and hands every other row
--- through.
function Transcript.layout(rows, ctx)
  local items = {}
  local count = rows_length(rows)
  local run_start = nil
  local closed = false
  local runs = {}
  for i = 1, count do
    local row = rows[i]
    if Transcript.is_foldable(row) then
      if closed and run_start then
        runs[#runs + 1] = { run_start, i - 1 }
        run_start = nil
        closed = false
      end
      run_start = run_start or i
      closed = false
    elseif Transcript.is_task_notice(row) then
      closed = run_start ~= nil
    elseif run_start then
      runs[#runs + 1] = { run_start, i - 1 }
      run_start = nil
      closed = false
    end
  end
  if run_start then
    runs[#runs + 1] = { run_start, count }
  end

  local next_run = 1
  local i = 1
  while i <= count do
    local run = runs[next_run]
    if run and run[1] == i then
      local last = run[2]
      local reaches_end = last == count
      local last_row = rows[last]
      local live_thought = reaches_end and ctx.live_thinking and not Transcript.is_task_notice(last_row)
      items[#items + 1] = layout_group(rows, i, last, ctx, live_thought)
      next_run = next_run + 1
      i = last + 1
    else
      items[#items + 1] = { kind = "message", index = rows[i].index }
      i = i + 1
    end
  end
  return items
end

return Transcript
