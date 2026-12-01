# Open Notes for Android

An offline-first note taking app for Android, modelled on Apple Notes and built with
Material You (Material 3, dynamic color) and Jetpack Compose.

This is the first prototype. Apps for other platforms are
planned; the data model is already designed for them (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [../spec/](../spec/)).

## Features

- **Folders** with nested subfolders (expand/collapse a parent on the folders screen; a parent's
  list includes the notes of all its subfolders, labelled with their subfolder), note counts, *All Notes*, the default *Notes* folder and
  *Recently Deleted* (30 day retention, recover or delete permanently).
- **Rich text editor**
  - Paragraph styles: Title, Heading, Subheading, Body, Monospaced, Block quote
  - Bold, italic, underline, strikethrough, highlight, inline code, links
  - Inline formulas (LaTeX with live preview, Σ in the formatting panel; tap a formula to edit it)
  - Bulleted, dashed and numbered lists, **checklists** (auto-sorting checked items: a setting,
    and per note "Standard / Off / On" in the note menu), indentation (also Tab / Shift+Tab on
    hardware keyboards); inside a list item, arrows in the bottom bar move it (with its
    indented children) up or down among its siblings
  - Web addresses are recognised as links (tap one, then the link chip above the bar opens it);
    **Cleanup links** (Settings, on by default) strips tracking parameters from pasted or
    shared links
  - Markdown-style shortcuts while typing: `- `, `* `, `1. `, `[] `, `> `, `# `, `## `, `### `
  - **Tables** (add/remove rows and columns, header row – "Header" toggle in the table's toolbar)
  - **Photos, files, drawings and scanned documents** as attachments, full-screen image viewer;
    take photos directly from the note; optionally also save them to the gallery
    (Settings → *Save new photos to gallery*, off by default) and save any photo to the gallery
    from the full-screen viewer
  - **Image size and crop**: long-press an image for Small / Medium / Large / Full width /
    Original size and Crop (also a button in the full-screen viewer); crop as a rectangle or in
    perspective (drag the four corners onto a page photographed at an angle; a magnifier above
    the finger shows the corner being moved). The crop replaces the image; undo brings the
    original back until the note is closed
  - **Draw on images** (long-press menu or the viewer's button): the drawing tools over the
    image; the drawing is baked into the image, which it replaces (undo works as for a crop)
  - Removed, cropped and drawn-on images are deleted from the sync server right away; their
    local copy stays for undo until the note is closed
  - The full-screen viewer swipes through all images of the note
  - Built-in **document scanner** (no Google Play services): photograph a page, drag the corners
    onto its edges, and get a straightened page in color, grayscale or high-contrast document mode;
    multiple pages per scan
  - **Selection across lines**: long-press a word to select it, then drag on or move its two
    handles over any number of lines – paragraphs, list items and checklists alike; the note
    scrolls while a handle is held at the top or bottom edge. Format, cut, copy or delete the
    selection; a tap puts the cursor back. In *Select* mode you can also tap paragraphs to select
    them whole
  - **Slash menu**: type `/` on an empty line for styles (headings, lists, checklist, quote,
    code) and inserts (divider, table, image, file, drawing, formula, link); typing on filters
    it, the keyboard stays open
  - Divider lines (button in the formatting panel), undo/redo, autosave
- **Search** across all notes (full-text, prefix matching) with highlighted snippets, how often
  each note matches ("3 matches") and matching **clipboard** snippets and files (tap copies or
  previews), and
  **find in note** with match navigation
- **Tags**: write `#tag` anywhere in a note and browse notes by tag
- **Smart folders** (saved filters by tags, dates, checklists, attachments, pinned, folders)
- **@mentions** of contacts (type `@`), **links between notes** (type `>>`) and **collapsible sections** under headings
- Pin notes, move between folders, duplicate, swipe to pin/delete (with undo)
- Note list grouped by date (Today, Yesterday, Previous 7 Days…) or sorted by title/created,
  list and gallery layouts; optionally the app opens in *All Notes* instead of the folders
  (Settings → *Start in All Notes*, off by default)
- Share notes as plain text, Markdown, or as an **Open Notes file** (`.opennote`) that another
  Open Notes user can open to get a full copy with formatting, tables and attachments; share text/images *into* the app to create notes;
  "New note" launcher shortcut
- **Everything is encrypted on the device**: database (SQLCipher) and attachments, with the key held
  by the phone's secure hardware, so the app opens without a password
- **Sync without a server** (Settings → Sync, the default, decision 0021): "Sync my devices"
  starts a local group (12-word passphrase, shown once); other devices join by scanning or
  typing the code a device of the group shows, or show one themselves. Devices on the same
  network find each other (mDNS via `NsdManager`) and sync directly – end-to-end encrypted, a
  change shows on the other device in about 0.2 s. The administrator device removes devices
  (new key and passphrase) and can **connect a server** later ("Use a server"); a server group
  can **stop using the server** again. Server groups can sync over the local network too ("Local
  network" switch, off by default – firewalls and many networks block it). Only while the app is open.
- **Sync** with an Open Notes server, end-to-end encrypted (Settings → Sync): create an account
  (you get a 12-word recovery passphrase, shown once) or add the phone to one by scanning or
  typing the one-time code another device shows; a phone can also show a code for a computer to
  type ("Add a device" at the end of the device list, after a fingerprint or screen-lock check).
  Any device removes the others except the administrator device; the administrator device also
  regenerates the passphrase and key (after the same check); any device becomes the
  administrator device with the passphrase, also right when logging in with it. **Cloud
  storage** shows what the account uses on the server – text and images/files as a bar against
  the limit the server sets, with the number of notes and other entries – and tells you when it
  is full: the sync icon turns into a cloud with an exclamation mark and a banner above the
  folders and notes lists says that some changes aren't synced (they wait on the phone)
- **Updates** from the GitHub releases (Settings → Updates, decision 0023): a check once a day
  (can be switched off); a newer version shows an icon next to the sync icon, which leads to the
  **Update** button – the app downloads and installs it (Android asks the first time). Optionally
  installs updates automatically. Or get updates with **Obtainium**, which reads the same
  releases.
- **Clipboard**: text snippets and files (up to 100 MB) for your other devices, with a share
  target for text and files, a paperclip button and countdowns; they live 1 day by default,
  1 minute to 1 month as set in Settings → Clipboard (can be turned off)
- **File previews**: tapping a file (in a note or on the clipboard) shows its name, type, size and
  date, the content of text files, and *Open* / *Download* (save a copy). Files are limited to
  100 MB. With sync, files other than images are downloaded only when you open or download them
  (a cloud icon shows they are not on the phone yet) – text files up to 100 KB as soon as their
  preview opens; backups download them first
- Export/import of all data, either as an `.onbackup` file encrypted with a password chosen for
  that export, or a plain `.zip` (documented formats)
- Light/dark/system theme, dynamic color
- Two-pane layout (list + note side by side) on tablets and unfolded foldables

## How it is built

```mermaid
flowchart LR
    ui["Jetpack Compose UI<br/>screens, block editor"] --> repo["repositories<br/>NotesRepository, SyncManager, …"]
    repo --> room[("Room + SQLCipher<br/>encrypted attachments")]
    repo --> ffi["opennotes-ffi (UniFFI, Kotlin)"]
    ffi --> rust["Rust core: format, Markdown,<br/>crypto, backups, sync engine"]
    rust -->|"SyncStore callbacks"| room
    rust <-->|"HTTPS + WebSocket"| server["sync server"]
    keystore["Android Keystore<br/>(wraps the data key)"] --> room
```

Kotlin keeps the UI, the editor's per-keystroke work and Android integration (Room, WorkManager,
camera, sharing); everything that must match other platforms runs in the shared Rust core. Sync
runs while the app is open (WebSocket) and every 15 minutes in the background (WorkManager).

## Not yet implemented

Live shared notes / collaboration and notifying mentioned people (both build on sync; until then
notes can be shared as `.opennote` copies).

## Building

Requirements: Android Studio (or the Android SDK with platform 37 and NDK 28.2.13676358), JDK 17+,
and Rust via rustup with the Android targets and `cargo-ndk` – the shared core (`../core`) is
compiled as part of the Gradle build:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
```

```bash
./gradlew :app:assembleDebug      # build the APK
./gradlew :core:test :app:testDebugUnitTest   # run unit tests
```

The app targets Android 15+ (`minSdk 35`).

## Project layout

- `core/` – the note model used by the editor and the bridge to the shared Rust core (`../core`)
- `app/` – Android app (Room, Compose UI)
- `docs/ARCHITECTURE.md` – architecture of the Android app
- `../spec/` – cross-platform specs shared with the other Open Notes components: note and backup
  format (`FORMAT.md`), encryption (`CRYPTO.md`), sync protocol (`SYNC.md`) and test vectors
