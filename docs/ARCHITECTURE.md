# Open Notes architecture

How the pieces fit together: the apps, the shared Rust core, and the sync server. The specs in
[`spec/`](../spec/) are the source of truth; this page is the overview with diagrams. Component
details are in each folder's README.

- [The big picture](#the-big-picture)
- [The Rust core and its crates](#the-rust-core-and-its-crates)
- [What is encrypted where](#what-is-encrypted-where)
- [How a client talks to the server](#how-a-client-talks-to-the-server)
  - [A sync pass](#a-sync-pass)
  - [Live updates](#live-updates)
  - [Creating an account](#creating-an-account)
  - [Adding a device with a one-time code](#adding-a-device-with-a-one-time-code)
  - [Regenerating passphrase and key](#regenerating-passphrase-and-key)
- [Sync on the local network](#sync-on-the-local-network)
- [Design principles](#design-principles)

## The big picture

Every app keeps all notes locally, always encrypted, and works fully offline. Sync is optional:
a small self-hosted server stores **only ciphertext** and passes changes between a user's
devices. Everything that must behave the same on every platform – the note format, encryption,
merging, the sync engine – is written once in Rust and shared.

```mermaid
flowchart TB
    subgraph vps["Your VPS (Docker)"]
        direction LR
        CADDY["Caddy (HTTPS)"] --> SRV["opennotes-server"]
        SRV --> DB[("SQLite<br/>accounts, envelopes")]
        SRV --> BLOBS[("blob files")]
    end

    subgraph android["Android app (Kotlin, Compose)"]
        direction TB
        AUI["UI + editor"] --> AFFI["opennotes-ffi"] --> ACORE["Rust core<br/>sync engine"]
        ACORE --> AROOM[("Room + SQLCipher")]
        AUI --> AROOM
    end

    subgraph desktop["Desktop app (Rust, GTK 4)"]
        direction TB
        DUI["GTK UI + editor"] --> DAPP["opennotes-app"] --> DCORE["Rust core<br/>sync engine"]
        DCORE --> DSTORE[("opennotes-store<br/>SQLCipher")]
        DAPP --> DSTORE
    end

    ACORE <-->|"ciphertext only"| CADDY
    DCORE <-->|"ciphertext only"| CADDY
```

A web client (TypeScript on `opennotes-wasm`) is planned. The format, the crypto and the protocol
are specified in [`spec/`](../spec/) with test vectors; the Rust core, the Android tests, the
Wasm build and the server all run them.


## The Rust core and its crates

All crates live in one Cargo workspace (`core/`, `server/`, `desktop/`). The server uses the same
protocol crate as the clients, so both sides always agree on message types and encryption.

```mermaid
flowchart TB
    core["opennotes-core<br/>note model · JSON codec · derived values<br/>Markdown · AES-GCM · backups"]
    math["opennotes-math<br/>formulas (RaTeX → PNG)"]
    sync["opennotes-sync<br/>protocol types · keys & passphrase · pairing<br/>envelopes · compression · merge"]
    client["opennotes-sync-client<br/>sync engine · accounts · pairing<br/>HTTP + WebSocket"]
    store["opennotes-store<br/>encrypted local storage (SQLCipher)"]
    ffi["opennotes-ffi<br/>UniFFI: Kotlin / Swift"]
    wasm["opennotes-wasm<br/>wasm-bindgen: web"]
    app["opennotes-app<br/>desktop app layer"]
    gtk["opennotes-gtk<br/>desktop UI"]
    cli["opennotes-cli<br/>CLI + MCP server for agents"]
    server["opennotes-server<br/>sync server"]

    sync --> core
    client --> sync
    store --> sync
    store --> core
    ffi --> client
    ffi --> math
    wasm --> core
    app --> store
    app --> client
    gtk --> app
    cli --> app
    gtk --> math
    server --> sync
```

| Crate | In one sentence |
| --- | --- |
| [`opennotes-core`](../core/opennotes-core/) | The note format and everything derived from it, plus local encryption and backups. |
| [`opennotes-math`](../core/opennotes-math/) | Renders inline LaTeX formulas to images. |
| [`opennotes-sync`](../core/opennotes-sync/) | The sync protocol: types, keys, encryption of envelopes, merging. No I/O. |
| [`opennotes-sync-client`](../core/opennotes-sync-client/) | The sync engine every client runs, over a storage trait. |
| [`opennotes-store`](../core/opennotes-store/) | Encrypted local database (desktop). |
| [`opennotes-ffi`](../core/opennotes-ffi/) | Bindings for Kotlin and Swift. |
| [`opennotes-wasm`](../core/opennotes-wasm/) | Bindings for the web. |
| [`opennotes-cli`](../desktop/opennotes-cli/) | `opennotes`: the local notes for scripts and AI agents, also as an MCP server (decision 0022). |
| [`opennotes-server`](../server/) | The self-hostable sync server. |

## What is encrypted where

There are three kinds of keys. None of them ever reaches the server in readable form.

```mermaid
flowchart TB
    subgraph device["Each device"]
        DK["data key (random, 256 bit)<br/>in Android Keystore / system keyring"]
        DK --> LOCAL[("local database + attachments<br/>always encrypted")]
        KR["keyring: account key(s)<br/>+ device key pair (X25519)<br/>stored inside the encrypted database"]
    end

    subgraph user["The user"]
        PP["recovery passphrase<br/>12 words, shown once"]
    end

    subgraph server["Server (sees only this)"]
        ENV[("envelopes =<br/>AES-256-GCM(account key, record)")]
        BL[("blobs =<br/>AES-256-GCM(account key, attachment)")]
        WK["keyring wrapped with the passphrase<br/>(Argon2id + HKDF)"]
        BOX["one key box per device<br/>= keyring sealed to its public key"]
    end

    KR -->|"seals records"| ENV
    KR -->|"seals attachments"| BL
    PP -->|"wraps current account key"| WK
    KR -->|"sealed for each device"| BOX
```

- **Data key:** encrypts local data. It never leaves the device. Copying an app's data to another
  device doesn't make it readable there.
- **Account key(s):** encrypt what is sent to the server. Devices get them through their key box,
  from the device that added them, or by unwrapping them with the passphrase.
- **Passphrase:** 128 random bits, shown once. You need it only if all devices are lost. It also
  makes a device the admin device.

The server learns usernames, device names, record ids and types, sizes and timing – never note
content, titles, folder names or tags. Details: [spec/CRYPTO.md](../spec/CRYPTO.md) and
[spec/SYNC.md](../spec/SYNC.md#metadata-the-server-sees).

## How a client talks to the server

The client side is always the shared engine in `opennotes-sync-client`; the apps only call it
("register", "sync now", "show a pairing code") and provide storage through the `SyncStorage`
trait (desktop: `opennotes-store`; Android: Room through the `SyncStore` callback interface).

### A sync pass

Every record (note, folder, attachment, smart folder, clip, settings) travels as an **envelope**:
the record's JSON (zstd-compressed above 1 KB), encrypted with the account key and bound to its
type, id and revision. The server orders writes with a per-account sequence number and accepts a
write only if it is based on the current revision (compare-and-swap).

```mermaid
sequenceDiagram
    autonumber
    participant App as App (UI)
    participant Eng as Sync engine (Rust)
    participant DB as Local storage
    participant Srv as Server

    App->>Eng: sync now (after a save, on a notification, on start)
    Eng->>Srv: GET /v1/records?after=lastSeq
    Srv-->>Eng: envelopes changed since then + new seq + keyVersion
    loop each envelope
        Eng->>Eng: decrypt, decompress
        alt local copy unchanged
            Eng->>DB: write remote version
        else edited locally too
            Eng->>Eng: three-way merge (base, local, remote) by block
            Eng->>DB: write merged version (still to be pushed)
        end
    end
    Eng->>DB: which records are dirty?
    Eng->>Srv: PUT /v1/blobs/{id} (new attachments and file clips first)
    Eng->>Srv: POST /v1/records (envelopes with baseRevision)
    alt base is current
        Srv-->>Eng: ok, new revision + seq
        Eng->>DB: mark synced
    else someone wrote first
        Srv-->>Eng: conflict + current envelope
        Eng->>Eng: merge, push again next round
    else account storage full
        Srv-->>Eng: rejected quota_exceeded (blob: 507)
        Eng->>Eng: keep it dirty, retry on later passes
    end
    Eng->>Srv: GET /v1/blobs/{id} (missing images; other files when the user downloads them, decision 0018)
    Eng-->>App: report: which records changed (refresh the UI), storage full?
```

The settings' "Cloud storage" asks `GET /v1/account/storage`: bytes and counts of records (text;
`count.notes` says how many are live notes) and blobs (images and files) and the account's
limit, which the server operator sets (decision 0014). A pass reporting "storage full" turns the
sync icon into a cloud with an exclamation mark and shows a banner above the notes list.

### Live updates

While an app is open it keeps a WebSocket. The server only says "something changed" (the new
sequence number); the client then pulls as above. No content travels over the socket.

```mermaid
sequenceDiagram
    participant Phone
    participant Srv as Server
    participant Laptop

    Laptop->>Srv: GET /v1/events (WebSocket)
    Srv-->>Laptop: {"type":"seq","seq":41}
    Phone->>Srv: POST /v1/records (a changed note)
    Srv-->>Phone: ok, seq 42
    Srv-->>Laptop: {"type":"seq","seq":42}
    Laptop->>Srv: GET /v1/records?after=41
    Srv-->>Laptop: the changed note (ciphertext)
```

### Creating an account

```mermaid
sequenceDiagram
    participant U as User
    participant D as First device
    participant Srv as Server

    D->>D: new account key (keyring), passphrase (12 words), device key pair
    D->>D: Argon2id(passphrase) → wrapping key + auth key
    D->>Srv: POST /v1/accounts: username, auth key, keyring wrapped with the passphrase,<br/>public key, key box for this device, invite code
    Srv-->>D: session token (this device is the admin device)
    D->>U: shows the passphrase once – "I have saved it" to continue
```

### Adding a device with a one-time code

Either device can show the code (QR code and 8 characters, valid 5 minutes); the other scans or
types it. The two devices run **SPAKE2** with the code through the server, so the server can
neither learn the code nor slip in its own key.

```mermaid
sequenceDiagram
    participant S as Signed-in device
    participant Srv as Server (mailbox)
    participant N as New device

    S->>Srv: POST /v1/pairings
    S->>S: makes code K7QM-4XPA, shows QR + countdown
    N->>Srv: POST /v1/pairings/join (username) → ticket
    S->>Srv: SPAKE2 message A
    N->>Srv: SPAKE2 message B
    Note over S,N: both derive the same session key from the code
    N->>Srv: request = sealed(session key, public key + device name)
    S->>Srv: poll → request
    S->>S: opens request (wrong code → pairing ends)
    S->>S: "Add Pixel 8?" – user confirms
    S->>Srv: approve: key box for N + response = sealed(session key, keyring)
    Srv->>Srv: creates device N and its token
    N->>Srv: poll → response + token
    N->>N: opens the keyring, starts syncing
```

The other ways in: **passphrase login** (username + 12 words → auth key → the server returns the
wrapped keyring), used only when no other device is at hand.

### Regenerating passphrase and key

Only the administrator device can do this (after a fingerprint or screen-lock check on Android, fingerprint or login password on
the desktop). The old
passphrase stops working at once, removed devices get nothing, and everything on the server is
re-encrypted with the new key.

```mermaid
sequenceDiagram
    participant A as Admin device
    participant Srv as Server
    participant O as Other device

    A->>A: new passphrase + account key v2 (keyring v1+v2)
    A->>Srv: POST /v1/account/rotate: new auth key, new wrapped keyring,<br/>key boxes for the devices that stay
    Srv->>Srv: removes devices without a box, key version = 2
    A->>Srv: GET /v1/account/stale → old envelopes and blobs
    A->>Srv: same content, sealed with v2 (compare-and-swap, blobs replaced)
    O->>Srv: pull → keyVersion 2 is newer
    O->>Srv: GET /v1/devices/current/key-box → new keyring
    A->>Srv: nothing stale left → PUT /v1/account/key-boxes (only v2)
    O->>O: forgets key v1 on its next refresh
```

## Sync on the local network

[Decision 0021](../spec/decisions/0021-lan-sync-and-local-groups.md); core in `opennotes-sync` (`lan`, `group`) and
`opennotes-sync-client` (`lan::{node, peer, transport, host, pairing, discovery}`, `group`, `server_link`).
Devices of the same group that share a network sync directly with each other, with or without a
server. In every pair of devices, the one with the higher public key acts as a small server
(the **host**) and answers the same pull/push/blob requests as the real server. Its "revision"
is the local revision, its "seq" a local change counter. The other device runs the normal
sync engine against it. Changes travel on from device to device and to the server, and identical
copies arriving over both paths are recognised and not written twice.

```mermaid
flowchart LR
    subgraph wifi["Same WiFi"]
        P["Phone"] <-->|"Noise XXpsk3<br/>(device keys + account key)"| L["Laptop"]
        L <-->|"Noise"| T["Tablet"]
        P <-->|"Noise"| T
    end
    P <-.->|"HTTPS, if the group has a server"| S["Server"]
    L <-.-> S
    T <-.-> S
```

```mermaid
sequenceDiagram
    participant C as Client (lower public key)
    participant H as Host (higher public key)

    H-->>C: mDNS _opennotes._tcp, TXT g=<today's discovery tag>
    C->>H: preamble + Noise handshake (PSK from the account key)
    C->>C: is H's static key in the group's device list?
    H->>H: is C's static key in the group's device list?
    C->>H: hello (local groups: group state)
    H-->>C: hello (local groups: group state)
    C->>H: pull after=lastSeq
    H-->>C: envelopes with localSeq > lastSeq, sealed on the fly
    C->>C: merge as with the server (identical content: no write)
    C->>H: push (baseRevision = H's local revision)
    H->>H: compare-and-swap against its local revision, write
    H-->>C: ok / conflict + current
    H-->>C: seq (when something changes on H later)
```

Pairing a new device into a local group (either device can show the code):

```mermaid
sequenceDiagram
    participant U as User
    participant M as Member (shows the code)
    participant N as New device

    M->>M: open a port, code K7QM-4XPA, pairingId
    M-->>N: mDNS: TXT p=<pairingId>, n="Laptop" (only while open)
    M->>U: QR code (address + id + code) and the 8 characters, 5 min
    U->>N: scan, or type the code and pick "Laptop"
    N->>M: TCP connect
    M->>N: SPAKE2 message
    N->>M: SPAKE2 message
    Note over M,N: both derive the session key from the code – it never travels
    N->>M: request (public key, name) sealed with the session key
    M->>U: "Add Pixel 9?"
    U->>M: yes
    M->>N: response (groupId, keyring, group state) sealed with the session key
    N->>M: normal LAN connection (Noise), pull everything
```

**Local groups** are the default and have no server: the device list and the current key travel in a group state
signed with an administrator key that is derived from the recovery passphrase. Pairing uses the
same one-time code and SPAKE2 as with a server, over a direct connection. Removing a device
means a new key and passphrase, handed to the remaining devices in key boxes. Nothing has to be
re-encrypted, because a local group stores no envelopes.

## Design principles

- **Spec first:** formats and protocols are specified in `spec/` with test vectors; code follows.
  Crypto vectors come from an independent Python implementation.
- **Shared logic in Rust:** apps keep UI, platform integration and per-keystroke editing; they
  call the core coarsely (load, save, encrypt, sync).
- **Offline-first, always encrypted:** every app works without a server; local data is never
  stored unencrypted (except explicit user exports).
- **Forward compatible:** unknown fields are kept, unknown block types preserved, unknown
  envelope types or encodings kept aside until an update can read them.
- **No proprietary platform services:** no Google Play services, no Firebase.
- **One colour palette:** `design/palette.json`, turned into themes at build time.
