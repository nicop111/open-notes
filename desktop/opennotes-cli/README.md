# opennotes – command line client and MCP server

Reads and writes the notes of Open Notes on this computer – the same encrypted data the desktop
app uses, unlocked with the key from the system keyring – for scripts and AI agents (OpenClaw,
Hermes Agent, Claude Code …). Decision 0022 explains the design and the next steps.

```bash
opennotes search milk                      # notes and clipboard, "(3 matches)" per note
opennotes list --folder "Work/Projects"
opennotes show Groceries                   # the note as Markdown
echo "- [ ] bread" | opennotes append Groceries
opennotes create --title "Trip" --folder Work --text $'- [ ] passport\n- [ ] tickets'
opennotes trash "Old note"                 # to Recently Deleted (30 days)
opennotes clip "door code 4711"            # pin text to the clipboard
opennotes --json list                      # JSON for programs
```

Notes are named by id or title (exact, or the start of exactly one title). Text is simple
Markdown: `#` headings, `- [ ]` / `- [x]` checklist items, `*` bullets, `-` dashes, `1.` numbers,
`>` quotes, `---`, fenced code.

## For agents: MCP

`opennotes mcp` serves the tools `search_notes`, `list_notes`, `read_note`, `list_folders`,
`list_clipboard`, `create_note`, `append_to_note`, `replace_note`, `trash_note` and
`add_to_clipboard` over stdio. Add `--read-only` (or `OPENNOTES_READ_ONLY=1`) to leave out every
writing tool.

```json
{ "mcpServers": { "open-notes": { "command": "opennotes", "args": ["mcp", "--read-only"] } } }
```

Changes are normal edits: the desktop app shows them when its list reloads and syncs them with
its next pass. Start the app once first – the client never creates data.

From the checkout: `just cli search milk`, `just cli mcp`. Tests: `cargo test -p opennotes-cli`.
