# Open Notes for the desktop

A GNOME app (GTK 4, libadwaita) on top of the shared Rust core: folders, notes and the open note
side by side, collapsing to one column on narrow windows.

| Crate | Purpose |
| --- | --- |
| `opennotes-app` | Toolkit independent layer: data key in the system keyring, data paths, sessions (start over when the key is lost), backups, the sync worker (incl. pairing) |
| `opennotes-gtk` | The GTK 4 / libadwaita interface (binary `open-notes`) |

```mermaid
flowchart LR
    ui["opennotes-gtk<br/>window, editor, dialogs"] --> app["opennotes-app<br/>session, backups"]
    app --> store[("opennotes-store<br/>SQLCipher + encrypted files")]
    app --> keyring["system keyring<br/>(data key)"]
    app --> worker["sync worker thread<br/>+ WebSocket thread<br/>+ pairing thread"]
    worker --> engine["opennotes-sync-client"]
    engine --> store
    engine <-->|"HTTPS"| server["sync server"]
    worker -->|"SyncEvent via async-channel"| ui
```

Each worker thread opens its own store connection; the UI only receives events (status,
changed records, pairing steps) and refreshes.

## Build and run

```bash
sudo apt install libgtk-4-dev libadwaita-1-dev    # Debian/Ubuntu
cargo run -p opennotes-gtk --release              # from the repository root
```

### Debian package

```bash
desktop/packaging/build-deb.sh                    # → target/debian/open-notes-<version>-linux-debian-<arch>.deb
sudo apt install ./target/debian/open-notes-*-linux-debian-*.deb
```

The package installs `/usr/bin/open-notes`, the `.desktop` entry (app drawer, "Open Notes") and
the app icon (`desktop/packaging/`, same artwork as the Android launcher icon). Its dependencies
come from `dpkg-shlibdeps`, so a package built on a newer distribution needs that glibc/GTK.

*Updates* (decision 0023): once a day the app asks GitHub for the latest release (Settings →
Updates, on by default). A newer one shows an update icon next to the sync icon; its popover and
Settings link to the release page. To see it, run an "old" build:
`OPENNOTES_VERSION=v20260101-0000000 cargo run -p opennotes-gtk --example update_tour -- <dir>`
in the headless compositor (below).

### Windows

The same GTK client runs on Windows (decision 0006: "On Windows/macOS the same client can be
built with GTK"). Only two things differ, both in `opennotes-app`: "Confirm it's you" checks
the Windows password and uses Windows Hello (`src/auth_windows.rs` instead of PAM and fprintd),
and the data key is kept in the Windows Credential Manager ("Open Notes / data-key", via the
`keyring` crate). GTK 4 and libadwaita come from [MSYS2](https://www.msys2.org) (UCRT64), Rust
from rustup's GNU toolchain:

```bash
winget install MSYS2.MSYS2 Rustlang.Rustup Casey.Just
C:\msys64\usr\bin\bash -lc "pacman -S --needed mingw-w64-ucrt-x86_64-{gtk4,libadwaita,gcc,pkgconf,openssl,librsvg,adwaita-icon-theme,nsis}"
rustup toolchain install stable-x86_64-pc-windows-gnu
```

Then, from Git Bash in the repository (`desktop/packaging/windows-env.sh` sets up the paths):

```bash
just windows             # run the app (release build)
just test-windows        # tests of core, store, sync and the app layer
just windows-package     # → target/windows/open-notes-<version>-windows-x64.zip and -setup.exe
just clean               # free disk space: debug builds; on Windows the release build too
```

**Without a Windows machine**, GitHub builds the same packages
(`.github/workflows/windows.yml`, a Windows runner with MSYS2): every release tag gets the
installer attached to its GitHub release (`just release` pushes the tag; it follows 15–30 minutes
later; the zip stays out of releases), and Actions → Windows → Run workflow builds both on demand as a
workflow artifact (kept 3 days; tick "tests" to run the tests first). It runs only on these two
triggers because Windows runners count double against a private repository's Actions minutes.

The **installer** (`…-setup.exe`, NSIS, `desktop/packaging/open-notes.nsi`) installs for the
current user without administrator rights into `%LOCALAPPDATA%\Programs\Open Notes`, adds a
Start menu entry and an uninstaller (Settings → Apps); `/S` installs silently. The **zip** is the
same folder to run from anywhere: `bin/open-notes.exe` with the GTK DLLs, image loaders,
schemas and icons. The `.exe` carries the app icon (`com.example.OpenNotes.ico`, made from the
SVG by `desktop/packaging/make-ico.sh`, compiled in by `build.rs` with windres). Data lives in
`%APPDATA%\example\OpenNotes\data`; uninstalling keeps it. On the first LAN sync Windows asks
whether Open Notes may use the network – allow private networks.

**Microsoft Defender** (November 2026) flags MinGW binaries built with the workspace's release
profile (`opt-level = "s"`, fat LTO, stripped) as `Trojan:Win64/CobaltStrike.AMCS!MTB` – a
machine-learning heuristic (`!MTB`), also on build-script outputs – and blocks reading them.
Debug builds and release builds with opt-level 2, no LTO and no stripping pass, so
`windows-env.sh` sets exactly that for every release build on Windows (the zip is larger:
about 50 MB). If Defender ever blocks a build again, the copy in `build-windows.sh` fails with
"Permission denied"; report the file as a false positive at
<https://www.microsoft.com/wdsi/filesubmission>.

Not on Windows: the headless screenshot tours below (they need mutter); the installer is not
code-signed, so SmartScreen warns on first start ("More info" → "Run anyway").

Data lives in `~/.local/share/opennotes` (database, encrypted attachments, `encryption.json`);
the data key is stored in the GNOME keyring as “Open Notes / data-key”. For development, set
`OPENNOTES_DATA_DIR=/some/dir` to use a separate data directory.

## Features

Folders and subfolders (create, rename, delete via right click; the arrow after a folder's count
shows or hides its subfolders, folded by default like on Android), smart folders and tags
(browse), Recently Deleted (restore, delete permanently), full text search, pinning, moving,
duplicating, dragging notes onto folders; modified date next to each note in the list, modified
date and creation date ("Modified … | Created …") above the note when scrolling up at its top; notes shown as cards, active folder and note in the accent color; editor with paragraph styles, bold/italic/underline/strikethrough, checklists,
bulleted/dashed/numbered lists with indentation, links (note links open the note), inline
formulas (LaTeX, rendered by the core with RaTeX; Ctrl+M or the Σ button in the text options,
click a formula to edit or remove it), images; Markdown shortcuts (`- `, `[] `, `1. `, `# ` …); a **slash menu** (type `/` on an empty line: styles, divider, table, image, file, drawing, formula, link – type on to filter, Enter or Tab to choose); encrypted or plain backups
(compatible with Android; encrypted ones get a password chosen for that export), `.opennote`
sharing, Markdown export.

The note header has undo, redo, expand (the note fills the window, Ctrl+Shift+E) and a menu
(pin, move, duplicate, share, export, delete). The bottom bar matches the Android app:
text options (paragraph styles, marks, lists, indentation, table, divider), attachments (image,
file) and drawing. Tables are editable (cells, rows, columns, header row – the tools appear
while the cursor or the pointer is in the table); drawings are stored as PNG images like on
Android; files (up to 100 MB; also dropped onto the note) show as cards with type and size, and
a click opens a **preview**: name, type, size and date, the content of text files (`.txt`, `.md`,
`.csv`, source code …, first megabyte), **Download** (save a copy) and **Open** (default app).
With sync, files other than images are downloaded only when you open or download them (a
cloud icon on the card until then) – text files up to 100 KB as soon as their preview opens;
backups download them first. Clicking an image shows it full screen (Crop,
Draw on Image, Save As…, Esc closes; the side arrows, arrow keys or the scroll wheel move through all images of
the note); right-clicking an image sets its size (Small / Medium / Large / Full Width
/ Original Size), crops it or draws on it ("Draw on Image…": the drawing tools over the image;
the drawing is baked into the image, which it replaces). Cropping works as a rectangle or in
perspective (drag the four corners onto a page photographed at an angle); the crop replaces
the image. Undo (Ctrl+Z) brings back removed, cropped and drawn-on images until the app is
closed, although they are deleted from the sync server right away. Images are decoded in the background at the size they are shown and cached; links open with a click (hand cursor on hover), also web addresses typed or pasted as
plain text, in notes and clipboard snippets. **Cleanup Links** (Settings, on by default) strips
tracking parameters from pasted links. **Alt+Up / Alt+Down** (or the right-click menu) move a
list item with its indented children among its siblings. The note menu has "Sort Checked
Items" per note (Standard / Off / On).

The **clipboard** holds text and files (up to 100 MB): add files with the paperclip button, by
dropping them onto the page or with **Ctrl+V** – which pins whatever the system clipboard holds
(text, copied files or an image) right away, unless the text field has the focus. A file card
(thumbnail for images) opens the preview; right click offers Download…, Push to Top and Delete.
The page shows the sync icon too, so uploads are visible.

Select several notes with Ctrl/Shift-click to pin, move (also by dragging them onto a folder)
or delete them together (right click or the Delete key). Find in note with Ctrl+F or the search
button in the bottom bar. Search all notes with Ctrl+Shift+F from anywhere (or Ctrl+F outside a
note): a rounded field floats over the notes list; results show how often each note matches
("3 matches"), matching clipboard clips follow under "Clipboard" (click copies the text or
previews the file), and a note opened from the results has every hit highlighted, the first one
scrolled into view, with find in note ready to step through them. Enter, Tab, F3 or Ctrl+G in the
search field step through all hits one by one – through the hits of a note, then on to the next
result note (with Shift backwards). F11 (or Ctrl+Shift+E) shows the open note full-window. Text size: Ctrl+scroll, Ctrl+plus/minus/0 or the note menu (saved for
all notes).

**Settings** (gear button above the folders, Ctrl+comma) have a second page, *Shortcuts*, listing every keyboard shortcut and typing shortcut. The first page is laid out like on Android: style (system,
light, dark), text size, the synced note preferences (new notes start with a title, sort checked
items to the bottom, cleanup links, notes of subfolders), how long clipboard snippets live (1 minute
to 1 month, 1 day by default; only here, the clipboard page shows it), sync, backup export and
import, about, and what is encrypted where (short summaries that unfold into the details).

**Sync without a server** (Settings → Sync, the default, decision 0021): "Sync My Devices" starts a
local group; other devices join with the code a device of the group shows (or show one). Devices
on the same network find each other via mDNS and sync directly, end-to-end encrypted, in about
0.2 s. The administrator device removes devices (new key and passphrase), can connect a server
later ("Use a Server") and a server group can stop using it again. Server accounts sync over the
local network too (Local Network switch, off by default – firewalls and many networks block it).

*Firewall:* LAN sync uses TCP ports 47820 (sync) and 47821 (pairing) and UDP 5353 (mDNS). If a
firewall drops incoming connections (e.g. ufw on Ubuntu), other devices can't reach this
computer; allow Open Notes once – it holds on every network: `sudo ufw allow "Open Notes"`
(firewalld: `sudo firewall-cmd --permanent --add-service=open-notes && sudo firewall-cmd
--reload`). The `.deb` installs both profiles; nothing is opened automatically. Without the
package: `sudo ufw allow 47820:47821/tcp && sudo ufw allow 5353/udp`. The pairing page shows the
command when nobody connects within 15 s.

**Sync** (Settings → Sync): create an account on an Open Notes server
([server/README.md](../server/README.md)) – you get a recovery passphrase of 12 words, shown
once – or add this computer to an account: type the code a synced device shows, show a code
(and QR code) for a phone to type or scan, or use the passphrase. Synced devices add others
with “Add a Device” at the end of the device list; any device removes the others except the
administrator device, which also hands its role on and regenerates the passphrase and key; any
device becomes the administrator device with the passphrase (also right at a passphrase login). Each of these first asks for your fingerprint (fprintd) or login password.
Changes are sent right after saving and arrive from other devices within a second (WebSocket);
offline changes go out later. The dialog lists the account's devices; removing one logs it out. Edits to different paragraphs of the same note merge; if two
devices change the same paragraph, both versions are kept one below the other. The icon next
to undo and redo shows the status. **Cloud Storage** (below Security) shows what the account
uses on the server – text (notes and other entries) and images/files as a bar against the
server's limit, if any. When it is full, the sync icon turns into a cloud with an exclamation
mark and a banner above the notes list says that some changes aren't synced (they wait on this
computer).

Not yet: editing smart folders, image captions.

## Tests

- `cargo test -p opennotes-app` – startup states, keyring loss and starting over, backups with
  their own password, two
  desktop sessions syncing live through a local server.
- Sync in the real window (a local server and a headless second device in the same process):

  ```bash
  dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
      target/debug/examples/sync_tour <screenshot dir>
  ```
- LAN sync in the real window (decision 0021): it starts a local group and shows a code, a
  headless second device finds the pairing by mDNS on this machine's network, joins, and both
  sync notes in both directions without a server:

  ```bash
  dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
      target/debug/examples/lan_tour <screenshot dir>
  ```
- Visual smoke test of the real window in a headless compositor (no system keyring used):

  ```bash
  dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
      target/debug/examples/tour <screenshot dir> [backup.onbackup] [password]
  ```

  It imports the backup, types into a new note (shortcuts, lists, checklists), searches,
  resizes, writes screenshots and prints the saved document JSON.
- "Confirm it's you" on this machine (wrong password by default, then 10 s for a fingerprint):
  `target/debug/examples/auth_check [password]`.
- Keyring check in a throwaway D-Bus session (never touches the real keyring):

  ```bash
  HOME=$(mktemp -d) dbus-run-session -- sh -c \
    'echo -n test | gnome-keyring-daemon --unlock --components=secrets; target/debug/examples/keyring_check /tmp/kr'
  ```
