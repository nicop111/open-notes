# Installing the Open Notes sync server on a VPS

This package contains a prebuilt Docker image of the server. The VPS only loads and runs it,
so nothing is compiled there. Caddy in front of the server gets a Let's Encrypt certificate,
which gives you HTTPS without any extra setup.

```
open-notes-server-<version>/
├── open-notes-server-image.tar.gz   the server image (linux/amd64)
├── docker-compose.yml               server + Caddy
├── Caddyfile                        HTTPS, only /v1/* and /healthz are public
├── env.example                      settings → copy to .env
└── INSTALL.md                       this file
```

## What you need

- A VPS with Docker and the Compose plugin (`docker compose version` prints a version). 1 vCPU
  and 1 GB RAM are plenty for a family.
- A domain or subdomain, e.g. `notes.example.org`, with an **A record** (and AAAA for IPv6)
  pointing at the VPS.
- Ports **80 and 443** open in the VPS firewall. Caddy needs port 80 for the certificate
  challenge.

## Install

```bash
# On your computer: copy the package to the VPS
scp server/dist/open-notes-server-<version>-docker-amd64.tar.gz you@your-vps:

# On the VPS
tar xzf open-notes-server-<version>-docker-amd64.tar.gz
cd open-notes-server-<version>
docker load -i open-notes-server-image.tar.gz

cp env.example .env
nano .env                            # set OPENNOTES_DOMAIN (keep OPENNOTES_VERSION as it is)

mkdir -p data && sudo chown 10001:10001 data    # the server runs as user 10001
docker compose up -d
docker compose logs opennotes        # shows the invite code for the first account
```

Check that it's reachable: `curl https://notes.example.org/healthz` should answer `ok`.
The first start may take a minute while Caddy gets the certificate.

## First account and devices

1. In the Open Notes app, open **Sync** (Android: Settings → Sync, desktop: gear button → Sync).
2. Enter `https://notes.example.org` and a username, choose **Create an account** and paste
   the invite code from the log.
3. The app shows a **recovery passphrase** of 12 words, once. Write it down and keep it safe:
   you need it only if all your devices are lost.
4. Add more devices with a **one-time code**: on a synced device choose "Add a device" →
   "Show a code", then scan or type that code on the new device.

The first account becomes the server admin and can create invites. More accounts, e.g. for
family members, need an invite code:

```bash
docker compose exec opennotes /opennotes-server invite            # valid 7 days
docker compose exec opennotes /opennotes-server invite --days 30
```

## Updates

Build a new package on your computer (`server/package.sh`), copy and unpack it on the VPS,
then:

```bash
docker load -i open-notes-server-image.tar.gz
# in your existing folder: set OPENNOTES_VERSION in .env to the new version
docker compose up -d
```

Database migrations run on start. Keep the `data/` folder and `.env`. Only the image changes.

## Backups

```bash
docker compose exec opennotes /opennotes-server backup /data/backup-$(date +%F)
```

This writes a consistent copy of the database and the attachment blobs to
`data/backup-<date>`. Copy that folder anywhere: everything in it is end-to-end encrypted, and
nobody can read it without the users' devices or recovery passphrases. Stopping the server and
copying `data/` works too.

To restore a backup, stop the server (`docker compose down`) and replace `data/` with the
backup's contents: `opennotes.db` and `blobs/`. Then run `sudo chown -R 10001:10001 data` and
`docker compose up -d`. Devices notice that the server went back in time and upload what is
missing; nothing typed since the backup is lost.

## Settings (`.env`)

| Variable | Default | Meaning |
| --- | --- | --- |
| `OPENNOTES_DOMAIN` | – | Your domain; Caddy gets the certificate for it. |
| `OPENNOTES_REGISTRATION` | `invite` | `invite` (needs a code), `open` (anyone can sign up) or `closed`. |
| `OPENNOTES_VERSION` | from the package | The image tag to run. |
| `OPENNOTES_MAX_BLOB_BYTES` | 100 MiB | Largest attachment. |
| `OPENNOTES_DEFAULT_QUOTA` | no limit | Storage per account, e.g. `2G`. One account: `docker compose exec opennotes /opennotes-server quota <username> 10G` (or `none`, `default`; without a size it shows limit and usage). |
| `OPENNOTES_LOG` | `info` | Log level, e.g. `debug`. |

After changing `.env`: `docker compose up -d`.

Accounts: `docker compose exec opennotes /opennotes-server accounts` lists every account with
storage used / limit (e.g. `315 MiB / 5 GiB (6%)`), devices and last activity;
`docker compose exec opennotes /opennotes-server delete-account <username>` deletes one with its
devices, notes and files on the server (it asks you to type the username; the devices keep
their notes and stop syncing).

## Troubleshooting

- **No certificate / the browser warns:** check the DNS record (`dig notes.example.org`) and
  that ports 80/443 are open; then look at `docker compose logs caddy`.
- **The app can't connect:** type the address with `https://` and check
  `curl https://notes.example.org/v1/info`. It shows `"protocol":2`.
- **"Permission denied" in the server log:** `sudo chown -R 10001:10001 data`.
- **Metrics:** `/metrics` (Prometheus) is not published by the Caddyfile. Read it inside:
  `docker compose exec caddy wget -qO- http://opennotes:8080/metrics`.
