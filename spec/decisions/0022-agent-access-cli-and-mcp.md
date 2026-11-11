# 0022 – Access for AI agents: a command line client with an MCP server

- Status: proposed (asked by the owner: "API for agents like OpenClaw or Hermes Agent to read and
  write – how? CLI-only client?"); step 1 is built (`desktop/opennotes-cli`), steps 2–3 await the
  owner's decision
- Date: 2026-11-11

## Context

Agents such as OpenClaw or Hermes Agent should read and write the user's notes: look something
up, add items to a checklist, file a summary. Everything in Open Notes is encrypted – locally
with the data key, on the server end to end – so the server **cannot** offer a notes API: it
never sees plaintext (decision 0008). Any agent access has to run where a data key is, i.e. on
one of the user's devices or on a new device made for the agent.

Agents talk to tools in two common ways: running shell commands, and the **Model Context
Protocol** (MCP, JSON-RPC over stdio or HTTP). OpenClaw, Hermes Agent, Claude Code and most
other agents can use both.

Options considered:

1. **A REST API on the server** – impossible without giving the server the key, which ends end
   to end encryption. Rejected.
2. **An API inside the desktop app** (D-Bus or a local HTTP port) – works only while the app runs
   and ties agents to the GTK client.
3. **A command line client on the shared Rust layer** that opens the same encrypted store as the
   desktop app, with an MCP mode – runs without the app, scriptable, testable, and the same
   binary serves both ways agents call tools.
4. **A headless sync device for the agent** (its own device key in the user's sync group) – the
   agent runs on another machine (a VPS) and never touches a desktop's files.

## Decision (proposed)

Build option 3 now, keep 4 as the next step.

### Step 1 (built): `opennotes`, a CLI client with `opennotes mcp`

- Crate `desktop/opennotes-cli` on `opennotes-app` (the desktop's toolkit-free layer). It opens
  the desktop's data with the key from the system keyring and **never creates data**; nothing
  new is stored. Plaintext exists only in the process and in its output to the agent.
- Commands: `search`, `list [--folder]`, `show`, `folders`, `clips`, `create [--title]
  [--folder]`, `append`, `replace`, `trash`, `clip`; `--json` for machines; text to write comes
  from `--text` or standard input as simple Markdown (core `markdown_import`: headings, lists,
  checklists, quotes, dividers, code). Notes are named by id or title (exact, else a unique
  title start); ambiguous names are refused with the candidates.
- `opennotes mcp`: an MCP server over stdio (protocol 2025-06-18, also answers 2024-11-05 /
  2025-03-26) with the tools `search_notes`, `list_notes`, `read_note`, `list_folders`,
  `list_clipboard`, `create_note`, `append_to_note`, `replace_note`, `trash_note`,
  `add_to_clipboard` (read-only and destructive hints set).
- **`--read-only`** (or `OPENNOTES_READ_ONLY=1`) removes the writing tools – the safe default to
  suggest for agents that only need to look things up.
- No permanent deletion, no attachments in v1. `trash` is undoable in the apps for 30 days.
- Changes are ordinary local edits (new revision, dirty for sync); the running desktop app merges
  them with an open note (`save_document_merging`) and syncs them with its next pass.

Example agent configuration (MCP, stdio):

```json
{ "mcpServers": { "open-notes": { "command": "opennotes", "args": ["mcp", "--read-only"] } } }
```

### Step 2 (proposed): sync from the CLI

`opennotes sync` runs one pass (server and LAN) with the desktop's identity, so notes written
while the app is closed reach the other devices. Open: running it while the app's worker also
runs (two passes of one device – the engine is safe per record, but LAN ports would clash; the
CLI would skip LAN), and whether the app should be told about outside changes (D-Bus signal or
a file watch) to refresh its list at once.

### Step 3 (proposed): a headless agent device

`opennotes join <code>` pairs the CLI as **its own device** of the group (decision 0011 pairing
or LAN code, decision 0021) with its own data key copy in a file or keyring of the agent's
machine, and `opennotes mcp --sync` keeps it in sync. Revoking the agent = removing the device in
the apps (key rotation for the stronger guarantee, roadmap). Open questions for the owner:

1. Scope: should an agent device see everything, or only some folders? Folder-scoped access
   needs per-folder keys – a crypto spec change (similar to the planned per-note keys for
   sharing).
2. Should agent devices be marked as such in the device list (a `kind` in the device record)
   and be unable to become the administrator device?
3. MCP over HTTP (Streamable HTTP) for agents that can't start a local process – with which
   authentication?

## Consequences

- Agents get the notes without any change to the server, the formats or the crypto; the
  end-to-end promise holds (plaintext only on the user's machine, as with any client).
- An agent with the CLI can read everything the desktop user can – the keyring unlock is the only
  barrier. `--read-only` limits damage; per-folder scopes need step 3 and a spec change.
- The `.deb` ships `/usr/bin/opennotes` next to the app; `just cli …` runs it from the checkout.
- `core::markdown_import` and `core::search` are shared, so Android or a future CLI on another
  platform behave the same.
