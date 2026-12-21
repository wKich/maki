# Proposal

## Why

The shipped `ui.permission_prompt` slot gives Lua layers a synchronous, read-only
view seam, but `req` only carries raw `input`, scopes, and metadata. To draw a
useful prompt for shell, edit, write, or read requests, a layer would have to
parse shell syntax itself, read files asynchronously (which the view callback
cannot do), and duplicate the host's diff and redaction logic. This layer lets
views use host-normalized, pre-highlighted, permission-gated data and a sync
diff helper while the host keeps authorization and interaction.

## What Changes

- Additively project the shared normalized permission model onto `req`: aligned
  scope-to-rule pairs, structured bash data, tool-specific normalized fields,
  display metadata including a display-only effective command, pre-highlighted
  default body and structured spans. All content is gated by `session_read`;
  existing `input`, `scopes`, `allow_scopes`, `reason`, metadata, and `ctx`
  fields stay compatible.
- Add a synchronous `maki.ui.diff(before, after, opts?)` helper that reuses the
  core diff logic and named theme diff styles and returns `buf:line`-compatible
  styled lines without yielding.
- Precompute bounded, best-effort, read-only file context and hunk lines for
  edit, write, and read prompts before a Lua callback runs, only when a layer
  exists. Previews are cached snapshots, omitted on failure, gated by
  `session_read`, and never used for authorization.
- Define and test temporary `Buf` ownership for view callbacks: lines are
  snapshotted, click/change handlers and extra reply fields are stripped, and
  the callback task scope cleans up buffers.
- Document plugin-visible failure behavior (`nil`/defer/`prev` semantics,
  invalid returns, timeouts, awaited calls, repeated failures, redacted
  content) and update the generated Lua API and hand-written hooks/permissions
  docs.
- Keep host-owned prompt decisions, interaction, viewport, and the separate
  `permission.prompt` decision slot unchanged.

## Capabilities

### New Capabilities

- `permission-prompt-plugin-kit`: the plugin-facing contract of
  `ui.permission_prompt`, covering normalized request projection, the
  synchronous diff helper, host-precomputed file previews, pre-highlighted
  content, temporary buffer ownership, and plugin-visible failure semantics
  under `session_read` gating and the host-owned safety boundary.

### Modified Capabilities

## Impact

- `maki-lua`: permission view request/context tables and runtime dispatch,
  preview precompute/cache, new sync `maki.ui.diff` API, snapshot and buffer
  cleanup behavior, and slot sync-chain semantics needed to match the
  documented contract.
- `maki-agent`: consumes the shared normalized permission model from the
  sibling `permission-prompt-context` change and the display-only effective
  command from `permission-prompt-effective-command`; existing diff computation
  is reused; permission decisions and rule recording are unchanged.
- `maki-ui`: prompt presentation and built-in renderer from
  `permission-prompt-core-body`; existing named diff theme styles are reused; no
  new TUI behavior, keybindings, or interaction changes.
- Docs: generated Lua API reference and hand-written permission/hooks docs via
  `just gen-docs` and `just gen-docs-check`.
- Tests: Lua permission-view, UI/API, diff-helper, preview, redaction, and
  ownership tests; no changes to ACP, SDK, headless, session files, providers,
  or `permission.prompt`.
