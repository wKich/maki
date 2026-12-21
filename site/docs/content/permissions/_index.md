+++
title = "Permissions"
weight = 6
[extra]
group = "Reference"
+++

# Permissions

Maki uses a permission system to decide what each tool is allowed to do and when to ask you first.

Whether a project's `.maki` configuration loads at all is a separate question,
answered once per folder. See [folder trust](/docs/folder-trust/).

## Rule Layers

Rules come from four layers:

1. **Session rules**, set during the current session and stored with it, so a resume keeps them
2. **Config rules**, loaded from the global and project `permissions.toml`
3. **Builtin rules**, the hardcoded defaults
4. **Plugin rules**, declared by plugins via [`maki.api.register_permission_rule`](/docs/lua-api/#maki-api-register_permission_rule)

A matching deny in any layer blocks the tool, so a config deny always beats a plugin allow.

If a plugin [rewrites a call](/docs/hooks/#tool-slots), the rules and the prompt see the rewritten call.

## Check Flow

For every tool call, each scope resolves like this:

```
tool call
    │
deny rule matches?  ── yes ──►  blocked. no exceptions
    │ no
allow rule matches? ── yes ──►  runs
    │ no
YOLO active?        ── yes ──►  runs
    │ no
plan file write?    ── yes ──►  runs
    │ no
    ▼
default: prompt / allow / deny
```

A plugin can answer the prompt in your place through the
[`permission.prompt` slot](/docs/hooks/#permission-prompt).

### Plan Mode

Plan mode changes the flow for two kinds of tools:

- **File-write tools** may only write the plan file. No rule and no YOLO opens another path.
- **MCP tools** ask unless an allow rule names that tool. YOLO, `default = "allow"` and rules for the whole server do not count.

`bash` follows the normal flow. The agent is told to only read with it, but a command that an allow rule or YOLO covers can still change files.

## Builtin Defaults

| Tool | Without a rule of yours |
|------|-------------------------|
| `write`, `edit`, `multiedit`, `edit_lines`, `insert_lines` | Run inside the directory Maki started in (`/cd` does not move it) and in the memory notes. Any other path prompts |
| `task` | Runs |
| `bash`, `websearch`, `webfetch`, MCP tools | Prompt, or follow your `default` |
| `read`, `list`, `glob`, `grep`, `index`, `memory`, `skill`, `todo_write` | Always run, on any path. **Rules for them have no effect** |

To block a tool from the last row, turn its plugin off in `init.lua` with `plugins.read = { enabled = false }`.

Writes to Maki's own config prompt even inside your project. That covers any `.maki` folder and the global config directory, because code there runs at startup and can allow tools. Answering "always" there allows that one file rather than its folder.

`batch` and `code_execution` run without a prompt of their own, and each tool they call is checked separately. Inside `code_execution`, `open()` counts as `read` or `write`. Creating a directory works only where `write` would run without a prompt.

## TOML Configuration

There are two permission files:

- **Global**: `~/.config/maki/permissions.toml`
- **Project**: `.maki/permissions.toml` in the active Git checkout, or in the
  working directory outside Git

Rules from both files apply together. Where both set a `default`, the project wins.
In a folder you have not [trusted](/docs/folder-trust/), only the project's `deny` lists apply.

```toml
default = "deny"

[bash]
allow = [
    "cargo *",
    "git *",
]
deny = [
    "rm *",
    "sudo *",
]

[webfetch]
allow = ["https://docs.rs/*"]

[mcp.deepwiki]
allow = ["search", "fetch"]
```

Each tool gets its own section with `allow` and `deny` lists of [scope patterns](#scope-patterns). To cover every call of a tool, write `allow = true` or `deny = true`. MCP sections take [tool names](#mcp-tool-permissions) instead.

> **Check your deny rules with `/permissions`.** A file with a syntax error is skipped as a whole, deny rules included, and only the log says so. A tool section with a wrong value type, such as `deny = "rm *"` without the brackets, is dropped without a warning.

### The `default` key

Controls what happens when no allow or deny rule matches: `"prompt"` (built-in default), `"deny"`, or `"allow"`. Set it globally or per tool:

```toml
default = "deny"

[bash]
default = "prompt"
allow = ["cargo *"]
```

Here `cargo` commands run, other `bash` commands prompt, and every other tool that would prompt is denied.

`default = "allow"` works only in the global file. In a project file Maki ignores it, so a repository cannot grant itself full access.

## Scope Patterns

A pattern is compared with the command for `bash`, the path for file-write tools, the URL for `webfetch`, and the query for `websearch`.

| Pattern | Matches |
|---------|--------|
| `*` or `**` | Any value |
| `prefix*` | Values starting with prefix |
| `cmd *` | Bare `cmd` or `cmd` plus args (`pwd *` matches `pwd` and `pwd -L`, not `pwdx`) |
| `dir/**` | `dir` itself or anything under it |
| `exact` | Exact match only |

A `*` works only at the end of a pattern. `git * --force` does not match `git push --force`, because a `*` in the middle is a plain character.

## MCP Tool Permissions

The server name goes in the section title, and the lists hold tool names:

```toml
[mcp.deepwiki]
allow = ["search", "fetch"]

[mcp.github]
deny = ["admin_delete"]

[mcp.lean-lsp]
allow = ["*"]                   # every tool on this server
```

`default` works here too, for the tools no list names.

Server names may hold letters, digits and hyphens. Tool names may also hold underscores. Maki skips a rule with any other name and logs a warning.

## Permission Prompts

| Key | Action |
|-----|--------|
| `y` | Allow once |
| `s` | Allow for this session |
| `a` | Always allow for this project, saved to `.maki/permissions.toml` |
| `A` | Always allow globally, saved to `~/.config/maki/permissions.toml` |
| `n` | Deny once. You can type a reason for the agent, then press `Enter` |
| `d` | Always deny for this project |
| `D` | Always deny globally |

`s`, `a`, `A`, `d` and `D` ask for a second key: `Enter` or `y` confirms, any other key cancels.

Long prompt bodies scroll while the header, notices and answer hints stay
visible. `j`/`k`, `PageUp`/`PageDown` and `Home`/`End` move the body. `e`
toggles between the collapsed preview and the expanded body. None of these
keys answer or cancel the request.

A plugin can replace the body's presentation through the
[`ui.permission_prompt` slot](/docs/hooks/#permission-prompt-body). Decisions,
answer keys, confirmations, deny editing and layout remain host-owned, and
the slot only affects the TUI. Prompt data carries a structured cause from
the permission check, such as a missing allow rule, an outside-folder write,
a held rule, a plugin escalation or a forced prompt. The cause is
informational and never changes the decision. Layers without `session_read`
receive structural metadata and the cause kind, while content fields stay
redacted.

### Prompt Body

The built-in body is a pure view of the shared prompt model. It shows a
normalized description, the authorized bash command with syntax highlighting,
operator-aware wrapping, line numbers for multiline scripts, and total line and
byte counts. A safe leading `cd <dir> &&` becomes a separate workdir row, and
explicit workdir, timeout and background settings appear as metadata rows.

When a tool can determine the exact execution form before display, the prompt
shows the effective command and workdir with a display-only label. The
projection is computed only for calls that actually reach the prompt, is reused
by execution when the call is approved, and falls back to the authorized input
on timeout or failure. Scopes, rules, saved rules and decisions always use the
authorized input.

Scopes and generalized rules are deduplicated. Rules that equal their scope or
do not widen it are hidden, each scope shows the rule it generalizes to, and
broad rules such as `npm *`, MCP wildcards and `src/**` carry a `[broad]` flag.
These labels are advisory and never change a decision.

Built-in file previews are built from normalized input without reading files.
Edits show input snippet diffs with `-` and `+` markers, `edit_lines` shows its
line range, `write` labels append or replace intent when the input states it,
`read` shows its path and range, MCP calls show pretty key/value arguments,
`webfetch` shows URL, method and format, and unknown tools fall back to bounded
pretty JSON. Snippets are input text, not file context.

Plugin views on `ui.permission_prompt` can also receive a host-read `preview`
for `edit`, `write` and `read` prompts when the layer holds `session_read`.
That preview is a bounded, cached snapshot read before the callback runs. It is
marked `snapshot = true`, so it can be stale if the file changes before the
tool runs. Scopes, rules, decisions and validation always use the real tool
call. A missing file (except a new write), read error, non-UTF-8 content or
timeout omits the preview. Oversized content is truncated and marked
`truncated = true`. Callbacks cannot await filesystem reads or highlighting.
`maki.ui.diff` renders diff lines synchronously, while `req.default_body`,
display spans and preview lines arrive pre-highlighted.

Effect hints describe syntax observed in the command, such as destructive
verbs, redirects or file writes, network tools, privilege elevation,
substitutions and loops. Hints are advisory labels and never block or
auto-answer a request.

Oversized commands, heredocs, content and JSON payloads are capped before
highlighting, diffing or wrapping, and show total line and byte counts plus a
truncated marker when needed. Long payloads fold into a compact summary with
an expansion hint and render more lines when expanded, still within bounded
limits. Scopes, rules, warnings and the escalation cause never fold.

The keys are the same in a folder you have not
[trusted](/docs/folder-trust/#in-an-untrusted-folder), even one with no `.maki`
files. There `a` and `d` last for the session instead of reaching
`.maki/permissions.toml`.

When nobody can answer, a call that would prompt is denied. This happens with
`maki -p` and in [background subagents](/docs/lua-api/#maki-agent-session) that a
plugin starts. Add allow rules for what they need.

In ACP clients, "Allow always" lasts for the session. "Reject always" is saved
for the project, or reads "Reject for this session" in an untrusted folder.

### Scope Generalization

Allowing for the session or for longer saves a wider scope than the call you saw:

| Tool | You allow | Saved rule |
|------|-----------|------------|
| `bash` | `cargo test --all` | `cargo *` |
| File-write tools | `/path/to/file.rs` | `/path/to/**` |
| MCP tools | one call | Every call of that tool |
| `webfetch`, `websearch` | a URL or query | Exactly that URL or query |

A deny is saved as it is: `d` on `rm -rf build` blocks only `rm -rf build`. To block every `rm`, write `rm *` in `permissions.toml`. MCP is the exception, where a saved deny blocks the whole tool.

## Viewing and Removing Rules

`/permissions` lists the session, project, and global rules. Builtin and plugin rules are not listed. Select a rule and press `Ctrl+D` twice to remove it.

- Removing a project or global rule edits its `permissions.toml` and reloads Maki.
- In an untrusted folder the project's deny rules are listed read-only.

## YOLO Mode

YOLO mode skips the prompts. Toggle it with `/yolo`, or start with `--yolo`. The status bar shows `[yolo]` while it is on.

Deny rules still apply. Two kinds of calls still ask: MCP tools in [plan mode](#plan-mode), and calls that a [plugin sends to you](/docs/hooks/#asking-the-user).

`/yolo` is stored with the session, so a resume comes back the same way. `--yolo` only sets the starting value for sessions you never toggled.

To start in YOLO mode every time:

```lua
-- ~/.config/maki/init.lua
maki.setup({
    always_yolo = true,
})
```

## Bash Command Parsing

Maki splits a line into its commands and checks each one. `cd /tmp && cargo test` needs both `cd` and `cargo` to be allowed.

An allow rule covers the rest of the command, redirects included. `echo *` also allows `echo x > ~/.bashrc`.

A loop, an `if` or a `{ ... }` block counts as one command. With `cargo *` allowed, `for p in a b; do cargo test -p $p; done` still prompts.

### Lines That Allow Rules Cannot Cover

Maki cannot tell for sure what these lines run, so no allow rule covers them, not even `*`. They prompt, or follow your `default`, and run under YOLO:

- Command substitution: `$(...)`, backticks
- Process substitution: `<(...)`, `>(...)`
- Subshells: `(...)`
- Arithmetic expansion: `$((...))`
- A heredoc with a pipe, `&&` or `||` on its first line: `cat <<EOF | sh`
- Quotes that Maki and Bash may read differently: `"${x:-'...'}"`, `$'it\'s'`

An "always" answer does not help here. It saves a rule such as `echo *`, and the next `echo $(...)` prompts again.

### What a Deny Rule Misses

Deny rules also look inside loops, blocks and the lines above, with YOLO on too. `deny = ["rm *"]` blocks `for f in *; do rm "$f"; done` and `echo $(rm x)`.

A pattern matches from the start of a command, so **`rm *` does not stop an `rm` that another command starts**. Each form needs its own rule:

| Command | Rule that blocks it |
|---------|------|
| `sudo rm x` | `sudo *` |
| `bash -c "rm x"` | `bash -c *` |
| `find . \| xargs rm` | `xargs *` |
| `/bin/rm x` | `/bin/rm *` |
| `FOO=1 rm x` | `FOO=*`, for this variable only |

A deny list cannot name every form. To limit what the agent may run, set `default = "deny"` and list the commands you allow. A line with a syntax error is checked only for the commands Maki could find in it.

## Plugin Permissions

Lua plugins have a separate, unrelated gate. A `plugin.toml` manifest next to the Lua file controls which gated `maki.*` APIs it may call. No manifest means every gated call is denied, including for your own `init.lua`. The [Lua API reference](/docs/lua-api/#plugin-permissions) documents the manifest and lists every permission.

A `plugin.toml` you write grants everything it does not set to `false`, so an empty file grants everything.

These permissions limit which `maki.*` APIs a file reaches. They do not sandbox it, so [trust a folder](/docs/folder-trust/) only when you trust its Lua code.

Plugins that read or change the chat input need more permissions, see [chat input](/docs/lua-api/#chat-input).

### Session permissions

Three keys cover the session APIs:

| Key | Needed to | Examples |
|-----|-----------|----------|
| `session_read` | read what the conversation or the chat input says | `maki.session.export`, `maki.session.messages`, `maki.ui.input` |
| `session_write` | add, remove or create conversation content | `new`, `prompt`, `notify`, `delete`, `maki.task.remove` |
| `session_settings` | change how a session runs | `set_mode`, `set_title`, `maki.model.set` |

`maki.session.read`, `list`, `live`, `current` and `focus` need none of them. A call that also starts a turn, such as `prompt`, needs `agent` as well. For `maki.api.run_command`, the [commands page](/docs/commands/#plugin-access) lists what each command needs.

Without `session_read`, a plugin still receives [events](/docs/lua-api/#maki-api-create_autocmd), but without their conversation text. Maki warns once per plugin and event.

A layer on a tool call or on `permission.prompt` needs session permissions and the tool's own capability, see the [price table](/docs/hooks/#rules).

### Plugin egress: net_hosts

`net = true` lets a plugin reach any public host. `net_hosts` in the same
table narrows that to an allowlist:

```toml
# plugin.toml
[permissions]
net = true
net_hosts = ["api.acme.com", "*.acme.dev", "127.0.0.1:7777"]
```

| Pattern | Allows |
|---------|--------|
| `api.acme.com` | That host, on every port |
| `*.acme.dev` | `api.acme.dev`, but not `acme.dev` itself |
| `api.acme.com:443`, `*.acme.dev:8443`, `[::1]:7777` | That port only |

An empty list reaches no host at all. Maki ignores a pattern it cannot read, such as a bare `*`, and logs a warning.

The list also covers the `base_url` of any [provider the plugin registers](/docs/providers/#plugin-providers), so an auth hook cannot send credentials to a host the manifest does not name. A plugin that calls `maki.provider.register` must declare a non-empty list.

`maki.net.connect` opens raw TCP and only reaches hosts in `net_hosts`, so `net = true` alone is not enough for it. A loopback or LAN address also needs [`net.allowed_private_hosts`](#network-addresses).

## Network Addresses

`webfetch`, `websearch` and plugins that call `maki.net` cannot reach private, loopback or link-local addresses, even through a redirect. The model picks these URLs, so a page it reads could otherwise talk it into fetching `http://169.254.169.254/` or an admin panel on your LAN.

To reach a service on your own machine or network, list it in [`net.allowed_private_hosts`](/docs/configuration/#net).

A provider plugin may call its own origin without this check when the origin is a built-in default or one you set with `<SLUG>_BASE_URL` or `providers.toml`. A `base_url` that a third-party plugin declares is still checked.

### Proxies

Maki reads `HTTPS_PROXY`, `ALL_PROXY` and `NO_PROXY` in either case, and lowercase `http_proxy` for plain `http://`.

In a sandbox that blocks DNS, the proxy resolves the names. This does not work with `socks4://` and `socks5://`, so use `socks4a://` or `socks5h://` there. `maki.net.connect` skips the proxy.
