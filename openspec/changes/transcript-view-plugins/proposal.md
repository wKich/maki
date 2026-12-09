# Proposal

## Why

The transcript currently has one built-in compact mode, implemented in Rust, and a plugin can only render the tool calls it owns. A user who wants different grouping or a different summary has no seam to change it. Make the compact view one provider behind a public Lua API, so users can register their own transcript view while the UI keeps scroll, search, expansion, selection, and streaming behavior.

## What Changes

- Add `maki.api.register_transcript_view`, a named pure `layout(rows, ctx) -> items` hook. Items are pass-through `message` rows and `group` rows that hide a contiguous range and render a summary Buf. A `custom` item is reserved but not part of v1.
- Add the host side: row snapshot, async layout request/reply, incremental suffix contract, validation, timeout/error fallback to the full transcript, and provider lifecycle across load, reload, and unload.
- Add selection and toggling: `ui.transcript_view`, `/transcript [name|off|list]`, and the `transcript_toggle` built-in action. The selection is app-wide and display-only.
- Register the bundled `maki.compact` provider, built with the same API, reproducing the current compact behavior.
- Phase 1 keeps the Rust fold for `ui.compact_transcript = true`; the Lua provider is selectable with `ui.transcript_view = "maki.compact"`. After parity, the legacy boolean maps to the Lua provider and the Rust fold is removed.
- Keep per-call tool body formatting and provider-owned search, scroll, selection, or streaming out of scope. A separate tool render seam and the reserved `custom` item cover those later.

## Capabilities

### New Capabilities

- `transcript-views`: registration, layout contract, row/context/item model, permission redaction, lifecycle, incremental layout, validation, and fallback.

### Modified Capabilities

- `transcript`: compact mode becomes one selectable view provider; add runtime selection/toggle; the bundled provider preserves the existing compact behavior while the Rust implementation is phased out.

## Impact

- `maki-lua`: new public API, provider store, row/context/item conversion, layout request dispatch, and permission redaction.
- `maki-ui`: provider selection state, row snapshot construction, layout request/reply, item-to-segment cache, expansion/search integration, `/transcript` command, and `transcript_toggle` action.
- `maki-config`: `ui.transcript_view`, with `ui.compact_transcript` remaining as the legacy alias.
- `plugins/compact`: bundled provider, helper module, and tests.
- Docs and generated Lua API reference.
- No changes to provider requests, session files, headless/print output, or ACP behavior.
