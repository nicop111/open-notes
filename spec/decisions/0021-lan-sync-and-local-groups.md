# 0021 – LAN sync and local sync groups

- Status: decided (idea by the owner, worked out by Claude, approved by the owner incl. the
  answers below); built: milestones 1–3 in the core, the server, the desktop and Android
- Date: 2026-11-05

## Context

Sync today needs the server for everything: it orders writes (`serverSeq`), does
compare-and-swap on a per-record server revision, relays pairing and holds the device list.
Two devices on the same desk send every keystroke through a VPS, and a user without a server
can't sync at all.

The owner wants:

1. devices of the same account to sync **directly when they are on the same network** (WiFi);
2. a **local sync group that needs no server**;
3. both at the same time.

Agreed in conversation: **one sync identity per device.** A device belongs to at most one group.
The group has a server or is local-only, and a local group can connect a server later. LAN sync
runs among the group's devices in both cases.

## Decision

The details are in `spec/SYNC.md` ("LAN sync and local groups") and `spec/CRYPTO.md` ("LAN
transport and local groups").

### 1. Every device is a small server for its peers

- In each pair of devices on the LAN, one device is the **host** and the other the **client**.
  The device with the **higher** X25519 public key (compared as bytes) is the host. Only the
  client keeps state about the pair, exactly as a client keeps state about the server today.
- The host answers the same pull / push / blob requests as the server:
  - its "server revision" of a record is the record's **local `revision`**;
  - its "seq" is a new per-device **local change counter** (`localSeq`), stamped on every
    record write (UI edit, merge, server pull, peer push).
- Push is **compare-and-swap against the host's local revision**. On a conflict the host answers
  its current version, and the client merges (local wins) and pushes again. There is exactly one
  merger per exchange, and the merge, conflict copies and envelopes are the existing ones. So two
  devices converge for the same reasons as with the server.
- A record a host accepted from a peer is an ordinary local write. It stays dirty towards the
  host's server and towards its own hosts, so changes travel on: A → B over WiFi, then B → server.
  When the same content reaches a device twice (from the server and from a peer), the second
  merge is identical and nothing is written.
- **Rule for every engine (server and LAN):** if a merged or pulled version equals the local
  content (ignoring `revision`), the device does **not** write the record; it only updates its
  sync state. Without this rule, identical copies arriving over the server and the LAN would bump
  revisions back and forth.

### 2. Transport and discovery

- TCP on a random port, encrypted and authenticated with **Noise `XXpsk3`**:
  - the static key is the device's X25519 key;
  - the PSK is derived from the current account key, so only group members can connect.
- After the handshake, each side checks the other's static key against the group's device list:
  - server groups use `GET /v1/account` (public keys are already there);
  - local groups use the signed group state (section 4).

  So a removed device can't use the LAN even before the key is regenerated.
- **Discovery:** mDNS / DNS-SD `_opennotes._tcp`. The TXT record carries a **discovery tag**, an
  HMAC of the account key and the UTC date, so other people on the network can't tell which
  devices belong together or follow one device for longer than a day. A manual "host:port"
  entry covers networks that block multicast.
  - desktop: the pure-Rust `mdns-sd` crate;
  - Android: `NsdManager` (AOSP, no Play services – decision 0003), with a multicast lock while
    the app is open.
- **Real time:** the connection stays open while both apps run. The host sends `seq`
  notifications as the server does over the WebSocket, and the client pushes after local saves.
- **Low latency (owner's wish):** a change should show up on the other device in **under 250 ms**
  over WiFi, compared with about one second over the server today, which is mostly local delays:
  - Android: 400 ms save delay, 500 ms waiting for more saves, 150 ms bundling;
  - desktop: 400 ms save delay, 150 ms bundling.

  While a peer is connected, editors save at most every 150 ms while typing (throttled instead
  of debounced), and LAN pushes go out within 20 ms of a save. Server pushes keep their slower
  timing. See `spec/SYNC.md`, "Latency".

### 3. Server groups (milestone 1)

- Nothing new to set up: devices of a server account find each other and sync over the LAN on
  their own once a setting "Sync over the local network" is on. It was on by default; the
  owner turned the default **off** (2026-12-01) because firewalls, VPNs and many networks make
  it unreliable – the apps say so next to the switch. Local groups always use the LAN.
- **Key rotation and device removal stay server operations.** The LAN only uses the current key
  and the server's device list. A device whose keyring is older reads its key box from the server
  first, and while the server is unreachable it keeps using the key it has.

### 4. Local groups (milestone 2)

- **Creating:**
  - the device generates a group id, a keyring, its device key and a **recovery passphrase**
    (12 words, shown once – same rules as decision 0011);
  - the passphrase derives the group's **administrator signing key** (Ed25519), so whoever knows
    the passphrase can act as administrator;
  - the administrator device stores the signing key in its encrypted database.
- **Group state:** a small object exchanged at every LAN connection, with two parts:
  - the latest **epoch**, signed by the administrator key: key version, administrator public
    key, the KDF salt, and the devices that have the current key;
  - **additions**: devices paired since that epoch (any member can pair, as with server
    accounts).

  The higher epoch wins, and additions are merged as a union.
- **Pairing:** the existing one-time code (QR or typed) and SPAKE2, over a direct TCP connection
  instead of the server relay. The QR code carries the address.
- **Removing a device or regenerating** needs the administrator signing key. The administrator
  device:
  - makes a new account key and a new passphrase;
  - writes key boxes for the devices that stay;
  - signs the new epoch with the **old** administrator key.

  Every member hands the new epoch to the others (the old PSK still works, but only for devices
  listed in the new epoch). A removed device learns that it was removed and deletes its group
  data; its notes stay.
- **Nothing to re-encrypt:** a local group stores no envelopes anywhere – they exist only during
  an exchange. So regenerating is instant, and two administrators regenerating at the same time
  is harmless: the epoch with the higher number, then the smaller signature, wins.
- **Taking over:** entering the passphrase on another device derives the signing key there, and
  that device signs an epoch naming itself administrator.

### 5. Connecting a server to a local group (milestone 3)

- The administrator device registers with the group's current keyring (the user types the
  passphrase, or regenerates).
- For every other device of the group it creates a server device with a new endpoint
  `POST /v1/devices` (administrator only: public key, name, key box → device id, token).
- It hands each device its token in the next epoch, sealed to that device's public key.
- The group then works as a server group. Records upload once; duplicates from several devices
  end as identical merges.

### 6. Storage

- Per record: `localSeq`.
- Per host (on the client side):
  - `peer(publicKey, name, lastSeq, pushedSeq, lastSeenAt)`;
  - `peer_record_state(publicKey, type, id, hostRevision, base, syncedLocalRevision,
    blobSent)`.

  The existing server columns and `record_state` stay as they are, so the server path needs no
  migration.
- Peers are identified by **public key**, not device id: local devices get server device ids
  only when a server is connected.
- **Tombstones:** in a group with LAN sync, deleting a record always leaves a tombstone. Today a
  record that never reached the server is dropped, but a peer may already have it.

## Consequences

- One engine for both remotes: `opennotes-sync-client` gets a `Remote` trait implemented by the
  HTTP client and a new LAN client, plus a host side that answers requests from a storage
  connection. The `SyncStorage` trait grows peer methods, which affects `opennotes-store` and Room
  through `opennotes-ffi` (new tables and a migration).
- New dependencies:
  - in the core: `snow` (Noise), `ed25519-dalek`;
  - on the desktop: `mdns-sd`.
- New test vectors: PSK and discovery-tag derivation, administrator key derivation, epoch
  signatures, the LAN pairing messages.
- Android syncs over the LAN only while the app is open. Background LAN sync would need a
  foreground service and is left open.
- Metadata on the LAN: an observer sees that a device runs Open Notes (the service type), traffic
  sizes and timing, and – for one day – which devices share a group. Content, names and device
  lists stay encrypted.
- Milestones can ship separately: 1 (server groups over LAN) needs no group management; 2 and 3
  build on it.

## Owner's answers (2026-11-05)

- **Local is the default.** Setting up sync creates a local group; a server is an upgrade
  ("Use a server"). LAN sync is on in every group. This answers question 3.
- **Leaving the server is possible** for every server group, also one created on a server
  (answers question 5):
  1. The administrator device downloads every file the server has.
  2. It signs a local epoch with the administrator key. That key comes from the same passphrase
     and is cached by all devices as the account's `adminKey`.
  3. It calls `POST /v1/account/leave`.
  4. The server deletes all data at once and answers `410 group_left` with the signed group
     state for 90 days.

  The other devices switch to a local group with the same keyring and keep syncing over the
  LAN. Details: `spec/SYNC.md`, "Leaving the server".
- **Pairing on the LAN** works like server pairing, with the server taken out:
  - either device shows the code, and the other scans or types it;
  - the showing device announces the open pairing via mDNS with its name;
  - SPAKE2 runs over a direct TCP connection;
  - the member confirms "Add *name*?".

  Details: `spec/SYNC.md`, "Pairing on the LAN".
- **Order of the milestones:**
  1. The LAN engine and transport, tested with server groups.
  2. Local groups with LAN pairing – the new default.
  3. Connecting and leaving a server.

  The new server endpoints are:
  - `POST /v1/devices`;
  - `POST /v1/account/leave`;
  - `adminKey` on the account.

- **Removing devices in a local group: administrator only** (answers question 1). Other
  devices can't remove each other, and the administrator device can't be removed.

- **Discovery tag changes daily** (answers question 2): HMAC of the account key and the UTC
  date; today's and yesterday's tags are accepted.

- **Fixed ports** (after the first test with a desktop firewall that drops incoming
  connections): LAN sync listens on TCP **47820**, an open pairing on **47821**, each falling
  back to a free port if taken (discovery and the QR code carry the actual port). Random ports
  could only be allowed with a rule for the whole network, per network. The desktop packages
  ship a firewall profile ("Open Notes": 47820–47821/tcp, 5353/udp for mDNS), and the apps say
  when the other device could not be reached.

- **Changes from nearby devices wait before going to the server** (owner's choice): the
  device that made a change uploads it; the others wait 2 s plus 1 s per 2 MB of its file, at
  most 20 s, and upload it only if it hasn't arrived on the server by then. Without the wait,
  a photo went to the server once per device. Details: `spec/SYNC.md`, "Rules for every
  engine".

## Open questions for the owner

1. ~~Removing devices in local groups~~ – answered: administrator only.
2. ~~Discovery tag~~ – answered: daily.
3. ~~On by default~~ – answered: yes, local is the default.
4. **Manual "host:port"** for networks without multicast: left out of the first version, added
   if needed.
5. ~~Leaving the server~~ – answered: yes.
