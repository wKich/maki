-- What a compaction summary says and how the agent resumes after it. Disabling
-- this leaves maki's short built-in texts, so compaction itself stays on.

local P = require("compaction_prompts")

-- A blank field reaches a layer as nil. P.prompt holds no instructions, so
-- maki appends them to whichever prompt goes out.
maki.api.set_slot("agent.compact", function(prev, req, ctx)
  local default = req.system == nil and req.prompt == nil and req.input == nil
  req.system = req.system or P.system
  req.prompt = req.prompt or P.prompt
  if default then
    req.mode = "fork"
  end
  local res = prev(req, ctx)
  res.resume = P.resume
  return res
end)
