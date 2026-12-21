# Proposal

## Why

Tool input hooks already rewrite a call before permission checks, and the prompt
reflects that authorized input. But the bash tool also transforms the call after
approval: `parse_cd_hint` moves a leading `cd` into `workdir`, and
`rtk_rewrite` swaps the command through the external `rtk` helper. The prompt
therefore shows a command the user will not actually run, so review can differ
from execution.

## What Changes

- Add a display-only prompt projection (effective command, workdir, description,
  rewritten indicator, bounded metadata) to the shared permission prompt model,
  `AgentEvent::PermissionRequest`, the UI view request, and the Lua
  `ui.permission_prompt` request additively.
- Add an optional, bounded tool invocation projection hook invoked only when a
  prompt is actually needed (after rules, YOLO, and `permission.prompt` layers
  have declined to decide), never for auto-allowed calls.
- Have bash compute `parse_cd_hint` and `rtk_rewrite` once for the projection and
  reuse the cached result in execution, so the displayed command and workdir
  equal what runs; on timeout, failure, or unavailable projection, show the
  authorized input and let execution follow its existing rewrite path.
- Keep the projection off the UI thread, bound it by a deadline, respect the
  `rtk` config and full output mode, and fall back to raw input.
- Render the effective command and rewritten indicator in the prompt body and
  expose them to Lua prompt views with `session_read` gating.
- Keep permission scopes, rule matching, rule generalization, saved rules,
  `permission.prompt` decisions, and authorization entirely based on the
  authorized input and current scope computation; the projection is never used
  for authorization or rule persistence.

## Capabilities

### New Capabilities

- `permission-prompt-effective-command`: display-only effective execution
  projection for permission prompts, the tool-facing projection hook and bounded
  fallback, caching between display and execution, additive propagation to prompt
  consumers, content gating, and the authorization boundary.

### Modified Capabilities

## Impact

- `maki-agent`: shared prompt model and `PermissionRequest` additive display
  fields; `ToolInvocation` projection hook and cache; `tool_dispatch.rs` and
  `permissions.rs` invoke projection only at the prompt emission point; no
  changes to scope checking, rule matching, generalization, rule persistence, or
  non-TUI behavior.
- `maki-lua`: `register_tool` optional projection callback with a pre-permission
  read-only ctx, runtime request/deadline/cache handling, additive fields for
  `ui.permission_prompt`, and `session_read` redaction/warning.
- `plugins/bash`: projection callback for `parse_cd_hint` and `rtk_rewrite`,
  with the handler reusing the cached projection.
- `maki-ui`: prompt request stores the projection; built-in body renders the
  effective command and rewritten indicator (composing with
  `permission-prompt-core-body`); the Lua view request carries it.
- Docs: permissions, hooks, and the generated Lua API reference.
- Non-TUI frontends (ACP, SDK, print/headless) ignore the additive field; their
  prompts, decisions, and outputs are unchanged.
