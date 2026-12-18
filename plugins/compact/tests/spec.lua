local Transcript = require("maki.transcript")

local failures = {}

local function case(name, fn)
  local ok, err = pcall(fn)
  if not ok then
    table.insert(failures, name .. ": " .. tostring(err))
  end
end

local function eq(actual, expected, msg)
  if actual ~= expected then
    error((msg or "") .. "\nexpected: " .. tostring(expected) .. "\n  actual: " .. tostring(actual))
  end
end

local function mock_ui()
  local original = maki.ui.buf
  local bufs = {}
  maki.ui.buf = function()
    local b = { lines = {} }
    function b:set_lines(lines)
      self.lines = lines
    end
    bufs[#bufs + 1] = b
    return b
  end
  return bufs, function()
    maki.ui.buf = original
  end
end

local function row(overrides)
  local r = { kind = "thinking", running = false, failed = false, header = "run" }
  for key, value in pairs(overrides or {}) do
    r[key] = value
  end
  return r
end

local function rows(list)
  local out = {}
  for i, overrides in ipairs(list) do
    local r = row(overrides)
    r.index = overrides.index or i
    out[i] = r
  end
  return out
end

local function ctx(opts)
  local c = {
    width = (opts and opts.width) or 80,
    start = 1,
    live_thinking = (opts and opts.live_thinking) or false,
    expanded = (opts and opts.expanded) or {},
  }
  function c:is_expanded(id)
    return self.expanded[id] == true
  end
  return c
end

local function layout(list, opts)
  local _, restore = mock_ui()
  local items = Transcript.layout(rows(list), ctx(opts))
  restore()
  return items
end

local function text(item)
  local out = {}
  for _, span in ipairs(item.body.lines[1]) do
    out[#out + 1] = span[1]
  end
  return table.concat(out)
end

local function group_of(items, position)
  local group = items[position or 1]
  eq(group.kind, "group", "expected a group at " .. tostring(position or 1))
  return group
end

case("counts_in_category_order", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "success" },
    { kind = "tool", tool = "bash", status = "success" },
    { kind = "tool", tool = "write", status = "success" },
    { kind = "thinking" },
    { kind = "thinking" },
    { kind = "thinking" },
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "glob", status = "success" },
    { kind = "tool", tool = "task", status = "success" },
  })
  eq(#items, 1)
  eq(text(group_of(items)), "2 commands, 1 edit, 3 thoughts, 4 reads, 2 tools")
end)

case("singular_forms", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "success" },
    { kind = "tool", tool = "read", status = "success" },
  })
  eq(text(group_of(items)), "1 command, 1 read")
end)

case("text_and_user_rows_stay_visible", function()
  local items = layout({
    { kind = "user" },
    { kind = "thinking" },
    { kind = "assistant" },
    { kind = "tool", tool = "read", status = "success" },
  })
  eq(#items, 4)
  eq(items[1].kind, "message")
  eq(items[1].index, 1)
  eq(items[2].kind, "group")
  eq(items[3].kind, "message")
  eq(items[4].kind, "group")
end)

case("question_and_moved_task_stay_visible", function()
  local items = layout({
    { kind = "thinking" },
    { kind = "tool", tool = "question", status = "success" },
    { kind = "thinking" },
    { kind = "tool", tool = "task", status = "success", background = true },
    { kind = "thinking" },
  })
  eq(#items, 5)
  eq(items[2].kind, "message")
  eq(items[4].kind, "message")
end)

case("a_task_notice_does_not_split_the_run", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "success" },
    { kind = "notice", task_end = "done" },
    { kind = "notice", task_end = "done" },
    { kind = "thinking" },
  })
  eq(#items, 1)
  eq(items[1].kind, "group")
  eq(items[1].first, 1)
  eq(items[1].last, 4)
  eq(text(group_of(items)), "1 command, 1 thought")
end)

case("activity_after_a_task_notice_joins_the_run", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "success" },
    { kind = "notice", task_end = "done" },
    { kind = "tool", tool = "read", status = "success" },
  })
  eq(#items, 1)
  eq(text(group_of(items)), "1 command, 1 read")
end)

case("a_live_thought_after_a_task_notice_extends_the_run", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "success" },
    { kind = "notice", task_end = "done" },
  }, { live_thinking = true })
  eq(#items, 1)
  eq(text(group_of(items)), "1 command, 1 thought")
  eq(group_of(items).live, true)
end)

case("a_task_notice_without_a_run_keeps_its_row", function()
  local items = layout({
    { kind = "notice", task_end = "done" },
    { kind = "thinking" },
  })
  eq(#items, 2)
  eq(items[1].kind, "message")
  eq(items[1].index, 1)
end)

case("settled_run_marks_success", function()
  local items = layout({
    { kind = "tool", tool = "read", status = "success" },
  })
  local group = group_of(items)
  eq(group.gutter.text, "● ")
  eq(group.gutter.style, "tool_success")
  eq(group.gutter.spins, false)
end)

case("failed_run_marks_error", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "error", failed = true },
  })
  local group = group_of(items)
  eq(group.gutter.text, "● ")
  eq(group.gutter.style, "tool_error")
end)

case("a_moved_call_reads_its_outcome", function()
  local items = layout({
    { kind = "tool", tool = "bash", status = "success", background = true, running = false, failed = true },
  })
  eq(group_of(items).gutter.style, "tool_error")
end)

case("running_run_spins_and_names_the_tool", function()
  local items = layout({
    { kind = "tool", tool = "glob", status = "in_progress", running = true },
  })
  local group = group_of(items)
  eq(group.gutter.style, "spinner")
  eq(group.gutter.spins, true)
  eq(text(group), "glob> run")
end)

case("parallel_running_tools_show_a_count", function()
  local items = layout({
    { kind = "tool", tool = "read", status = "in_progress", running = true },
    { kind = "tool", tool = "bash", status = "in_progress", running = true },
    { kind = "tool", tool = "bash", status = "in_progress", running = true, command = "cargo test" },
  })
  eq(text(group_of(items)), "bash (+2)> cargo test")
end)

case("bash_names_its_command_otherwise_the_header", function()
  local with_command = layout({
    { kind = "tool", tool = "bash", status = "in_progress", running = true, command = "ls -la" },
  })
  eq(text(group_of(with_command)), "bash> ls -la")
  local fallback = layout({
    { kind = "tool", tool = "bash", status = "in_progress", running = true, header = "run" },
  })
  eq(text(group_of(fallback)), "bash> run")
end)

case("counts_and_live_detail_share_the_row", function()
  local items = layout({
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "glob", status = "in_progress", running = true, header = "run" },
  })
  eq(text(group_of(items)), "1 read · glob> run")
end)

case("instructions_are_deduped", function()
  local items = layout({
    { kind = "tool", tool = "read", status = "success", instructions = { "AGENTS.md" } },
    { kind = "tool", tool = "read", status = "success", instructions = { "AGENTS.md" } },
    { kind = "tool", tool = "read", status = "success", instructions = { "CLAUDE.md" } },
  })
  local body = text(group_of(items))
  eq(body, "3 reads, 2 instructions")
end)

case("usage_is_right_aligned", function()
  local list = {
    { kind = "tool", tool = "read", status = "success", usage = "10 tokens" },
  }
  local items = layout(list, { width = 40 })
  local body = text(group_of(items))
  eq(#body, 39)
  eq(body:sub(-9), "10 tokens")
  eq(body:sub(1, 6), "1 read")
end)

case("expanded_run_uses_the_minus_marker_and_drops_the_detail", function()
  local list = {
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "bash", status = "in_progress", running = true },
  }
  local items = layout(list, { expanded = { ["run:1"] = true } })
  local group = group_of(items)
  eq(group.gutter.text, "− ")
  eq(group.gutter.style, "tool_dim")
  eq(text(group), "1 read")
  eq(group.live, false)
end)

case("a_live_thought_is_claimed_only_while_collapsed", function()
  local list = { { kind = "tool", tool = "read", status = "success" } }
  local claimed = layout(list, { live_thinking = true })
  local group = group_of(claimed)
  eq(text(group), "1 thought, 1 read")
  eq(group.live, true)
  local expanded = layout(list, { live_thinking = true, expanded = { ["run:1"] = true } })
  eq(text(group_of(expanded)), "1 thought, 1 read")
  eq(group_of(expanded).live, false)
end)

case("a_narrow_row_gives_the_counts_up_for_the_activity", function()
  local items = layout({
    { kind = "tool", tool = "read", status = "success" },
    { kind = "tool", tool = "bash", status = "in_progress", running = true, header = "run" },
  }, { width = 20 })
  eq(text(group_of(items)), "bash> run")
end)

case("a_suffix_starts_at_its_absolute_row", function()
  local list = {
    { index = 5, kind = "tool", tool = "read", status = "success" },
    { index = 6, kind = "thinking" },
  }
  local items = layout(list)
  local group = group_of(items)
  eq(group.first, 5)
  eq(group.last, 6)
  eq(group.id, "run:5")
end)

if #failures > 0 then
  error(table.concat(failures, "\n"))
end
