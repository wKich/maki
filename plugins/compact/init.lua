-- The bundled compact transcript view: one summary line per run of thinking
-- and tool calls. Registered through the same public API a user's view uses,
-- so it doubles as reference code.
local Transcript = require("maki.transcript")

maki.api.register_transcript_view({
  name = "compact",
  incremental = true,
  layout = function(rows, ctx)
    return Transcript.layout(rows, ctx)
  end,
})
