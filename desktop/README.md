# Open Notes for the desktop

A GNOME app (GTK 4, libadwaita) on top of the shared Rust core: folders, notes and the open note
side by side, collapsing to one column on narrow windows.

| Crate | Purpose |
| --- | --- |
| `opennotes-app` | Toolkit independent layer: data key in the system keyring, `encryption.json` (password-wrapped key), data paths, sessions, backups |
| `opennotes-gtk` | The GTK 4 / libadwaita interface (binary `open-notes`) |

## Build and run

```bash
sudo apt install libgtk-4-dev libadwaita-1-dev    # Debian/Ubuntu
cargo run -p opennotes-gtk --release              # from the repository root
```

Data lives in `~/.local/share/opennotes` (database, encrypted attachments, `encryption.json`);
the data key is stored in the GNOME keyring as “Open Notes / data-key”. For development, set
`OPENNOTES_DATA_DIR=/some/dir` to use a separate data directory.

## Features

Folders and subfolders (create, rename, delete via right click), smart folders and tags
(browse), Recently Deleted (restore, delete permanently), full text search, pinning, moving,
duplicating, dragging notes onto folders; modified date next to each note in the list, modified
date and creation date ("Modified … | Created …") above the note when scrolling up at its top; notes shown as cards, active folder and note in the accent color; editor with paragraph styles, bold/italic/underline/strikethrough, checklists,
bulleted/dashed/numbered lists with indentation, links (note links open the note), inline
formulas (LaTeX, rendered by the core with RaTeX; Ctrl+M or the Σ button in the text options,
click a formula to edit or remove it), images; Markdown shortcuts (`- `, `[] `, `1. `, `# ` …); encrypted or plain backups
(compatible with Android), `.opennote` sharing, Markdown export, encryption password.

The note header has undo, redo, expand (the note fills the window, Ctrl+Shift+E) and a menu
(pin, move, duplicate, divider, share, export, delete). The bottom bar matches the Android app:
text options (paragraph styles, marks, lists, indentation), table, attachments (image, file,
divider) and drawing. Tables are editable (cells, rows, columns, header row – the tools appear
while the cursor is in the table); drawings are stored as PNG images like on Android; file
attachments open in the default app; clicking an image shows it full screen (Save As…, Esc
closes); links open with a click (hand cursor on hover).

Not yet: editing smart folders, image captions, sync.

## Tests

- `cargo test -p opennotes-app` – startup states, keyring loss and password recovery.
- Visual smoke test of the real window in a headless compositor (no system keyring used):

  ```bash
  dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
      target/debug/examples/tour <screenshot dir> [backup.onbackup] [password]
  ```

  It imports the backup, types into a new note (shortcuts, lists, checklists), searches,
  resizes, writes screenshots and prints the saved document JSON.
- Keyring check in a throwaway D-Bus session (never touches the real keyring):

  ```bash
  HOME=$(mktemp -d) dbus-run-session -- sh -c \
    'echo -n test | gnome-keyring-daemon --unlock --components=secrets; target/debug/examples/keyring_check /tmp/kr'
  ```
