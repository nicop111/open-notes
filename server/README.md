# Open Notes sync server

`opennotes-server` keeps the notes of your devices in sync. It is **end-to-end encrypted**: the
server stores and forwards ciphertext only and never sees note content, folder names, tags or
file names (protocol: [spec/SYNC.md](../spec/SYNC.md)). One small Rust binary (≈ 4 MB Docker
image), SQLite and files on one volume – a 1 vCPU / 1 GB VPS is plenty for a family.

## Self-hosting on one VPS (Docker + Caddy)

You need a VPS with Docker, a domain name pointing at it, and ports 80 and 443 open.

```bash
git clone https://github.com/nicop111/open-notes.git && cd open-notes/server
cp .env.example .env                 # set OPENNOTES_DOMAIN=notes.example.org
mkdir -p data && docker run --rm -v "$PWD/data:/d" alpine chown 10001:10001 /d
docker compose up -d --build         # builds the image; later: pull from the registry
docker compose logs opennotes        # "Invite code for the first (admin) account: XXXX-…"
```

Caddy gets a Let's Encrypt certificate automatically. In the Open Notes app, choose **Sync**,
enter `https://notes.example.org`, a username and the invite code, and choose “Create an Account”.
The app shows a recovery passphrase of 12 words once – write it down. Other devices join with a
one-time code from a device that already syncs. The first account becomes the server admin
(may create invites).

**More accounts:** `docker compose exec opennotes /opennotes-server invite` prints a new invite code
(valid 7 days, `--days N` to change). Admins can also create invites from the app (API
`POST /v1/invites`).

**Updates:** `git pull && docker compose up -d --build`. Database migrations run on start.
Protocol 2 (decision 0011) can't use protocol 1 accounts: a server upgraded from it starts empty
(the log says so) and every device sets up sync again – their notes are all still local.

**Backups:** `docker compose exec opennotes /opennotes-server backup /data/backup-$(date +%F)`
writes a consistent copy of the database and the blobs into `data/backup-…`; copy that folder
anywhere. Everything in it is already end-to-end encrypted – without the users' passphrases or
devices nobody can read it. (Stopping the server and copying `data/` works too.)

**Forgotten passphrase:** the server cannot reset it – it never knew it. The admin device can
regenerate it (new passphrase and new key) as long as it is logged in; with all devices and the
passphrase lost, the notes on the server can't be recovered.

## Configuration

Environment variables (see [spec/SYNC.md](../spec/SYNC.md#packaging)):

| Variable | Default | Meaning |
| --- | --- | --- |
| `OPENNOTES_LISTEN` | `0.0.0.0:8080` | Address to listen on (plain HTTP; put a TLS proxy in front). |
| `OPENNOTES_DATA_DIR` | `/data` | Database and blobs. |
| `OPENNOTES_DATABASE_URL` | `sqlite://$DATA_DIR/opennotes.db` | Only SQLite for now. |
| `OPENNOTES_BLOB_STORE` | `file://$DATA_DIR/blobs` | Only files for now. |
| `OPENNOTES_PUBLIC_URL` | – | The URL clients use (for logs). |
| `OPENNOTES_REGISTRATION` | `invite` | `open`, `invite` or `closed`. |
| `OPENNOTES_MAX_BLOB_BYTES` | `104857600` | Largest attachment (100 MiB). |
| `OPENNOTES_LOG` | `info` | Log filter, e.g. `debug` or `opennotes_server=debug,tower_http=info`. |

Monitoring: `GET /healthz` (also used by the Docker health check) and `GET /metrics`
(Prometheus). Keep `/metrics` internal if you don't want to publish account counts – e.g. with a
Caddyfile that only proxies `/v1/*` and `/healthz`.

## Without Docker

```bash
cargo build --release -p opennotes-server     # from the repository root
OPENNOTES_DATA_DIR=/var/lib/opennotes target/release/opennotes-server
```

Put any TLS reverse proxy with WebSocket support in front (Caddy, nginx, Traefik).

## Development

```bash
cargo test -p opennotes-server                 # unit tests + protocol tests against a live server
cargo run -p opennotes-server                  # needs OPENNOTES_DATA_DIR, e.g. ./tmp
docker build -f server/Dockerfile -t open-notes-server .   # from the repository root
```

See [CLAUDE.md](CLAUDE.md) for the code layout.
