# Open Notes sync server

`opennotes-server` keeps the notes of your devices in sync. It is **end-to-end encrypted**: the
server stores and forwards ciphertext only and never sees note content, titles, folder names,
tags or file names. It's one small Rust binary in an empty Docker image (a few MB), with SQLite
and files on one volume; a 1 vCPU / 1 GB VPS is plenty for a family. Protocol:
[spec/SYNC.md](../spec/SYNC.md).

- [Self-hosting with Docker](#self-hosting-with-docker)
- [Configuration](#configuration)
- [Operations](#operations)
- [How it works](#how-it-works)
- [Development](#development)

## Self-hosting with Docker

You need:

- a VPS with Docker and the Compose plugin;
- a domain or subdomain (e.g. `notes.example.org`) with an A/AAAA record pointing at the VPS;
- ports 80 and 443 open.

[Caddy](https://caddyserver.com) runs next to the server and gets a Let's Encrypt certificate
automatically. Only the API (`/v1/*`) and `/healthz` are public; `/metrics` stays internal.

```mermaid
flowchart LR
    phone["Phone"] -->|"https://notes.example.org"| caddy
    laptop["Laptop"] -->|"HTTPS + WebSocket"| caddy
    subgraph vps["VPS – docker compose"]
        caddy["caddy:2<br/>:80 :443, Let's Encrypt"] -->|"http://opennotes:8080<br/>/v1/* and /healthz"| srv["open-notes-server<br/>runs as uid 10001"]
        srv --> data[("./data<br/>opennotes.db + blobs/")]
    end
```

There are two ways to get the image onto the VPS.

### Option A: build on your computer, copy the image (recommended)

The VPS compiles nothing. On your computer (Docker needed), from the repository root:

```bash
server/package.sh                    # builds for linux/amd64; for an ARM VPS: server/package.sh linux/arm64
# → server/dist/open-notes-server-<version>-docker-amd64.tar.gz (image + compose file + Caddyfile + INSTALL.md),
#   <version> = scripts/version.sh, e.g. v20261101-adecb1a (decision 0020)
scp server/dist/open-notes-server-<version>-docker-amd64.tar.gz you@your-vps:
```

On the VPS:

```bash
tar xzf open-notes-server-<version>-docker-amd64.tar.gz && cd open-notes-server-<version>
docker load -i open-notes-server-image.tar.gz
cp env.example .env && nano .env     # set OPENNOTES_DOMAIN=notes.example.org
mkdir -p data && sudo chown 10001:10001 data
docker compose up -d
docker compose logs opennotes        # "Invite code for the first (admin) account: XXXX-…"
```

The package's [INSTALL.md](deploy/INSTALL.md) has the same steps plus updates, backups and
troubleshooting. Building for `linux/arm64` on an x86 computer needs QEMU emulation for Docker
(`docker run --privileged --rm tonistiigi/binfmt --install arm64`) and is slow.

### Option B: build on the VPS

```bash
git clone https://github.com/nicop111/open-notes.git && cd open-notes/server
cp .env.example .env                 # set OPENNOTES_DOMAIN=notes.example.org
mkdir -p data && sudo chown 10001:10001 data
docker compose up -d --build         # compiles the server (a few minutes, needs ~2 GB RAM)
docker compose logs opennotes
```

### Connect the apps

1. Check the server: `curl https://notes.example.org/v1/info` shows `"protocol":2`.
2. In the app, open **Sync** (Android: Settings → Sync; desktop: gear button → Sync). Enter
   `https://notes.example.org` and a username, choose **Create an account** and paste the
   invite code.
3. Write down the **recovery passphrase** (12 words, shown once). You need it only if all your
   devices are lost.
4. Add other devices with a **one-time code**: on a synced device, "Add a device" → "Show a
   code", then scan or type it on the new device.

The first account is the **server admin** and can create invites. Each account has its own
**administrator device** ("admin device" in the protocol), by default the one that created it.
Nobody can remove it; it regenerates the passphrase and key. Any device can remove the other
devices.

## Configuration

Environment variables, set in `.env` for Docker Compose:

| Variable | Default | Meaning |
| --- | --- | --- |
| `OPENNOTES_DOMAIN` | – | (Compose only) your domain, for Caddy and the public URL. |
| `OPENNOTES_REGISTRATION` | `invite` | `open`, `invite` (needs a code) or `closed`. |
| `OPENNOTES_MAX_BLOB_BYTES` | `104857600` | Largest attachment (100 MiB). |
| `OPENNOTES_DEFAULT_QUOTA` | – (no limit) | Storage limit per account (`500M`, `2G`, `1.5GiB`; binary units). Accounts can get their own with `quota`. |
| `OPENNOTES_LOG` | `info` | Log filter, e.g. `debug` or `opennotes_server=debug,tower_http=info`. |
| `OPENNOTES_LISTEN` | `0.0.0.0:8080` | Address to listen on (plain HTTP; a TLS proxy goes in front). |
| `OPENNOTES_DATA_DIR` | `/data` | Database and blobs. |
| `OPENNOTES_DATABASE_URL` | `sqlite://$DATA_DIR/opennotes.db` | Only SQLite for now. |
| `OPENNOTES_BLOB_STORE` | `file://$DATA_DIR/blobs` | Only files for now. |
| `OPENNOTES_PUBLIC_URL` | – | The URL clients use (shown in the log). |

## Operations

| Task | Command (in the folder with `docker-compose.yml`) |
| --- | --- |
| New invite code (7 days) | `docker compose exec opennotes /opennotes-server invite [--days 30]` |
| Storage of an account | `docker compose exec opennotes /opennotes-server quota <username> [10G \| none \| default]` – without a size: shows limit and usage (text / images and files) |
| All accounts with storage used / limit, devices, last activity | `docker compose exec opennotes /opennotes-server accounts` |
| Delete an account (devices, notes, files on the server; asks for the username) | `docker compose exec opennotes /opennotes-server delete-account <username> [--yes]` – the devices keep their notes and stop syncing; the username is free again |
| Backup | `docker compose exec opennotes /opennotes-server backup /data/backup-$(date +%F)` |
| Logs | `docker compose logs -f opennotes` |
| Health | `curl https://notes.example.org/healthz` → `ok` |
| Metrics (Prometheus) | `docker compose exec caddy wget -qO- http://opennotes:8080/metrics` |
| Update | Option A: load the new image, set `OPENNOTES_VERSION` in `.env`, `docker compose up -d`; Option B: `git pull && OPENNOTES_VERSION=$(../scripts/version.sh) docker compose up -d --build` |

- **Backups:** a backup is a consistent copy of the database plus the blobs, and it is end-to-end
  encrypted. Nobody can read it without the users' devices or recovery passphrases, so it can be
  stored anywhere. Restore by stopping the server and putting `opennotes.db` and `blobs/` back
  into `data/`. Devices notice that the server went back in time and upload what is missing.
- **Forgotten passphrase:** the server can't reset it; it never knew it. The admin device
  regenerates it (new passphrase and new key) as long as it is logged in.
- **Upgrading from protocol 1** (before decision 0011): the server can't use the old accounts. It
  starts empty and says so in the log, and every device sets up sync again; their notes are all
  stored locally.

### Server commands

All commands of the `opennotes-server` binary. In Docker, prefix them with
`docker compose exec opennotes /opennotes-server`; `--help` after any command explains it.

| Command | What it does |
| --- | --- |
| `serve` | Runs the server (the default without a command). |
| `invite [--days N]` | Prints a new invite code for one account (default 7 days). |
| `accounts` | Lists every account: storage used / limit, number of devices, last activity, server admin, left the server. |
| `quota <username>` | Shows an account's limit and usage (text / images and files, counts). |
| `quota <username> <size>` | Sets its own limit: `500M`, `5G`, `1.5GiB` (binary units). |
| `quota <username> none` | No limit for this account. |
| `quota <username> default` | Back to the server's default (`OPENNOTES_DEFAULT_QUOTA`). |
| `delete-account <username> [--yes]` | Deletes the account with its devices, notes and files on the server. Shows what will be deleted and asks you to type the username (`--yes` skips that). The devices keep their notes and stop syncing; the username is free again. |
| `backup <dir>` | Writes a consistent copy of the database and all blobs into a new directory. |
| `healthcheck` | Exits with 0 if the local server answers `/healthz` (used by the container). |

Example:

```
$ docker compose exec opennotes /opennotes-server accounts
USERNAME  USED / LIMIT              DEVICES  LAST SEEN
ann       315 MiB / 5 GiB (6%)      3        today      server admin
bob       1.2 GiB / no limit        2        3 days ago
2 accounts, 1.5 GiB in total

$ docker compose exec opennotes /opennotes-server quota ann 10G
ann: limit 10.0 GiB
used 315.2 MiB – text 2.1 MiB (812 records, 240 of them notes), images and files 313.1 MiB (96 blobs)
```

## How it works

The server is a plain mailbox: it authenticates devices, orders writes, stores what it gets, and
tells connected devices that something changed. It never decrypts anything; the protocol types
and the crypto come from the shared crate `opennotes-sync`, so client and server always agree.

```mermaid
flowchart TB
    subgraph srv["opennotes-server"]
        api["api.rs – axum routes under /v1<br/>Authed (Bearer token) · PairingCaller (token or ticket)"]
        auth["auth.rs – tokens, Argon2id hashes of auth keys,<br/>invites, failed-login limiter"]
        storage["storage/ – Storage trait<br/>SqliteStorage (WAL, compare-and-swap per envelope)"]
        blobs["blobs.rs – blob files, streamed"]
        hub["events.rs – per-account broadcast of new seqs"]
        sweep["lib.rs – every 30 s: delete expired clips and pairings"]
    end
    sync["opennotes-sync (shared crate)<br/>protocol types · names · key formats"]
    api --> auth
    api --> storage
    api --> blobs
    api --> hub
    sweep --> storage
    api -.-> sync
    storage --> db[("SQLite: accounts, devices + key boxes,<br/>records (envelopes), blobs, pairings, invites")]
    blobs --> files[("blobs/ account / id")]
```

| Endpoints | What for |
| --- | --- |
| `/v1/info`, `/v1/prelogin`, `/v1/accounts`, `/v1/sessions` | Server info, key derivation parameters, register, passphrase login |
| `/v1/account`, `/v1/account/keyring`, `/v1/devices/…` | Devices, wrapped keyring, key boxes, removing devices; `POST /v1/devices`: a local group connecting the server adds its devices (decision 0021) |
| `/v1/account/leave` | The group stops using the server: all its data is deleted, the account answers `410 group_left` with the signed group state for 90 days (decision 0021) |
| `/v1/account/admin…`, `/v1/account/rotate`, `/v1/account/key-boxes`, `/v1/account/stale` | Admin device, regenerating passphrase and key, re-encryption |
| `/v1/pairings…` | Adding a device with a one-time code (SPAKE2 mailbox) |
| `/v1/records` | Push (compare-and-swap) and pull of encrypted envelopes |
| `/v1/blobs/{id}` | Encrypted attachments |
| `/v1/events` | WebSocket: "the account changed, pull" |
| `/healthz`, `/metrics` | Health check, Prometheus metrics |

The full protocol, with request bodies, is in [spec/SYNC.md](../spec/SYNC.md). Sequence
diagrams of a sync pass, pairing and key rotation are in
[docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md#how-a-client-talks-to-the-server).

## Without Docker

```bash
cargo build --release -p opennotes-server --bin opennotes-server   # from the repository root
OPENNOTES_DATA_DIR=/var/lib/opennotes target/release/opennotes-server
```

Put a TLS reverse proxy with WebSocket support in front (Caddy, nginx, Traefik). For a quick
test on your home network, `OPENNOTES_LISTEN=0.0.0.0:18080 OPENNOTES_REGISTRATION=open` and
`http://<laptop-ip>:18080` in the apps work too (plain HTTP – only on a network you trust).

## Development

```bash
cargo test -p opennotes-server       # unit tests + protocol tests against a live server
cargo run -p opennotes-server        # needs OPENNOTES_DATA_DIR, e.g. ./tmp
docker build -f server/Dockerfile -t open-notes-server .   # from the repository root
```

A second device for manual tests: `cargo run -p opennotes-sync-client --example sync_cli -- <dir>
register|login|offer|join|…` (see the example's header). Code layout: [CLAUDE.md](CLAUDE.md).
