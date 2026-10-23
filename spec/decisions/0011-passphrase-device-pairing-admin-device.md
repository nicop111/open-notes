# 0011 – Recovery passphrase, device pairing and an admin device

- Status: decided (idea by the owner, worked out by Claude, approved by the owner incl. the answers
  below; not built yet)
- Date: 2026-10-22

## Context

In sync v1 (decision 0008) the user chooses an **encryption password**. It protects the account
key on the server, logs devices in, and also wraps every device's local data key (recovery after
a phone restore, encrypted backups). Problems:

- Whoever copies the server's database can guess passwords offline against the wrapped account
  key. Argon2id slows each guess down, but weak passwords still fall.
- Changing the password does not lock anyone out who already used it: they may have the account
  key, and everything stays encrypted with it (key rotation is an open question in `SYNC.md`).
- Removing a device only revokes its token. Anyone holding an unlocked device can remove all the
  other devices or change the password.
- One password has too many jobs: it unlocks the account, recovers local data, and encrypts backups.

The owner suggested a generated passphrase, QR codes to add devices, regenerating the secret, and
one admin device that can't be removed. The details were agreed in conversation:

- The passphrase is shown once, confirmed with a checkbox, and **never shown again**.
- Regenerating always replaces **both** the passphrase and the account key.
- Entering the passphrase can take over the admin role.

## Decision

### 1. Recovery passphrase

- When an account is created, the client generates **12 words** from the BIP-39 English list
  (2048 words; 128 random bits plus a 4 bit checksum, so typos are caught). The list is only used
  for its words and checksum; this is not a crypto wallet.
- The passphrase is shown **once**. The user continues only after ticking "I have saved my
  passphrase in a safe place" (no asking for words back). Copy, print and save-as-file are
  offered.
- **No device ever stores the passphrase**, so there is nothing to steal from a device and nothing
  to show again. A forgotten passphrase is replaced from any signed-in device by
  [regenerating](#4-regenerate-secret).
- Input is case-insensitive and ignores extra spaces, and words autocomplete (the first four
  letters of a BIP-39 word are unique). A wrong checksum is reported before anything is sent.
- **Key derivation:** the entropy is 128 random bits, so it can't be guessed and no slow KDF is
  needed. `master = HKDF-SHA256(ikm = 16 entropy bytes, salt = account salt)`, then
  `wrappingKey` and `authKey` as today (`info` strings with `/v2`). The server stores a
  SHA-256 hash of `authKey`; Argon2id goes away for accounts. Logging in becomes fast on every
  device.

### 2. Device keys

- Every device generates an **X25519 key pair** when it joins. The private key is stored in the
  local encrypted database, the public key is registered with the server as part of the device.
- The server keeps a **key box** per device: the account key sealed to the device's public key
  (X25519 → HKDF-SHA256 → AES-256-GCM, with the device id and key version as associated data).
  A device gets the account key from its own box.
- These boxes let a new key reach exactly the devices that should keep access. That is what makes
  regenerating and removing devices work.

### 3. Adding a device

**a) One-time code, as QR code and as text (the normal way)**

1. Either device opens "Add device" and creates a **pairing**:
   - A signed-in device uses `POST /v1/pairings`.
   - A new device uses an unauthenticated, rate-limited endpoint with the server and username.
   - An account has at most one open pairing; a new one replaces it.
   - The pairing lives **5 minutes**.
2. That device shows the **one-time code** in two forms:
   - **As text**, always, for devices without a camera: 8 characters of Crockford Base32 (40
     bits; no I, L, O or U, read case-insensitively), shown as `K7QM-4XPA`.
   - **As a QR code**, encoding `opennotes-pair:1?server=<url>&user=<username>&code=<code>`.
   - Below both, a **countdown** of the time left ("4:12"). At zero the code is gone and a
     "New code" button creates a fresh pairing.
   - The code never goes to the server.
3. The other device scans the QR code, or the user types server, username and code.
4. **The two devices check each other with the code (a PAKE).** The code is short, so it is not
   used as a key directly. The devices run SPAKE2 over the server with the code as password, which
   gives both the same session key. Neither the server nor anyone else can learn the code or test
   guesses offline. A wrong code ends the pairing (one guess per pairing).
5. Through that session key:
   - the new device sends its public key and device name;
   - the signed-in device asks "Add *Pixel 8*?";
   - on yes, it seals the account key to the new public key.
6. The server creates the device and its token and hands both to the new device.

Direction doesn't matter:
- **A phone with a camera** usually scans the code shown on the new device.
- **A PC without a camera** types the code shown on the phone.
- **Two devices without a camera** type the code.

**b) Type the passphrase.** This is for when no other device is at hand or all devices are lost.
The new device enters the server, the username and the passphrase. It logs in with `authKey`,
gets the passphrase-wrapped account key, unwraps it, registers its public key and stores its own
key box.

Any signed-in device may approve a pairing. The admin device can remove any device afterwards.

### 4. Regenerate secret

Only the **admin device** can do this, and only after a fingerprint or device PIN check
([6](#6-local-confirmation)). The steps:

1. **New secrets.** It generates a new passphrase and a new account key (key version + 1).
2. **Show the passphrase.** It shows the new passphrase once, with the checkbox.
3. **One request.** In a single request it uploads:
   - the new passphrase-wrapped key and the new `authKey`;
   - new key boxes for the devices to keep (removed devices get none and lose their tokens).

   The old passphrase stops working at once. Other devices stay signed in and pick up the new key
   from their boxes.
4. **Re-encrypt.** Every envelope and blob on the server is encrypted again with the new key
   (download, decrypt, encrypt, upload).
   - This can take a while with many attachments. It shows progress and can be resumed.
   - Until it is done, devices keep the old key to read old envelopes.
   - New writes use the new key.
   - Envelopes get a `keyVersion` field.
5. **Delete the old key.** When every envelope uses the new version, devices delete the old key.

A forgotten passphrase is a normal regenerate. A leaked passphrase or a stolen device is the
same, plus removing that device.

### 5. Admin device

- **Exactly one device per account is the admin device.** It is the device that created the
  account; for accounts upgraded from v1 it is the device that upgrades.
- The server enforces:
  - the admin device **can't be removed**;
  - only it may **remove devices**, **regenerate the secret** and **hand the admin role** to
    another device.
- **Passphrase takeover:** on any signed-in device, "Become admin device" asks for the
  passphrase. With it, that device becomes the admin device and the old one becomes a normal
  device it can then remove. This covers a broken, lost or stolen admin device. Logging in with
  the passphrase alone does **not** move the admin role silently.
- **Lost admin device and lost passphrase:** syncing keeps working on the remaining devices, but
  no device can be removed and nothing can be regenerated. The app warns about this when the
  admin device hasn't been seen for a long time.
- This is protection against someone holding one of your devices. It is enforced by the server,
  so it does not protect against a malicious server. A malicious server still can't read
  anything, and it can't plant its own device, thanks to the PAKE pairing and the key boxes.
- **Naming:** the existing `admin` flag of `/v1/account` (server operator, invites) is renamed
  `serverAdmin` so the two can't be confused.

### 6. Local confirmation

Showing a new passphrase, adding a device (before a code is shown or entered), regenerating,
removing devices and handing over or taking the admin role need a local check first:

- **Android:** `BiometricPrompt` with fingerprint or device credential (androidx.biometric, no
  Play services).
- **Windows:** Windows Hello.
- **macOS:** Touch ID or the login password.
- **Linux:** there is no common API: the desktop client asks for the fingerprint (fprintd over
  D-Bus) or the user's login password (PAM, service `open-notes`, which falls back to the
  system's `other` stack). polkit could replace it once the app is packaged.

This guards against someone using an unlocked device, not against malware.

### 7. Local data and backups

- **Local password wrap removed.** The local data key is protected only by the platform key store
  (Android Keystore, the keyring on desktop). "Set / change encryption password" disappears from
  every client.
- **Recovery after a phone restore or on a new device:** join again with a QR code or the
  passphrase, and sync fills the device. Restored app data that can't be opened is useless, so
  apps exclude their encrypted data from Android's device backup and transfer.
- **Encrypted backups:** the user chooses a password on every export (the export dialog asks; the
  import dialog asks for it). The format stays the same: a password-wrapped data key, now
  Argon2id.
- **Users without sync** don't get a passphrase. Their recovery path is backups, and the app
  reminds them to make one.

### 8. Removing a device

Removing a device revokes its token and leaves it out of all future key boxes.

- **Data already on the device stays there.** No remote wipe is possible without the device's
  cooperation; if it comes online, it wipes its sync data when it learns it was removed.
- To be sure a stolen device can't use a passphrase it might have seen: remove it **and**
  regenerate. The UI offers both together.

### 9. Moving from v1 (no compatibility kept, early development)

- **Protocol 2.** The server rejects v1 logins with `upgrade_required`.
- **Upgrade.** One signed-in v1 device runs "Upgrade account". It enters the old password once,
  then:
  1. generates a passphrase and the device key pair;
  2. becomes the admin device;
  3. runs a regenerate (new account key, everything re-encrypted).
- **Other devices** are signed out and join again by QR code. Their local data is complete, so
  nothing is lost; records written while they were signed out sync after joining.

## Consequences

- **Security:**
  - Offline guessing against the server's data stops being possible.
  - A leaked passphrase or a stolen device can be cut off completely (new key, re-encrypted data).
  - A stolen non-admin device can't lock the owner out.
- **Usability:**
  - Adding a device is one scan, or typing an 8-character code, with no password.
  - The passphrase is needed only when every device is gone.
  - Forgetting it is harmless while one device is signed in.
- **Cost:**
  - New crypto: X25519, key boxes, SPAKE2 pairing (RustCrypto `spake2`), key versions on
    envelopes, an HKDF-only account derivation.
  - New server tables (device public keys, key boxes, pairings, admin device) and endpoints.
  - A resumable re-encryption job in the sync engine (shared Rust core).
  - Camera QR scanning on Android without Play services (CameraX + ZXing core).
  - QR display and a countdown on every client.
  - New test vectors: passphrase → keys, key boxes, the pairing code format and the SPAKE2
    transcript.
- **Spec:** `SYNC.md` "Accounts and keys" and the account endpoints get rewritten, and `CRYPTO.md`
  gets "Recovery passphrase", "Device keys" and "Key boxes" sections. The local password
  wrap is removed from `CRYPTO.md`. Open question 1 ("key rotation") is answered.
- **Server metadata:** the server learns device public keys, which device is the admin, and when
  pairings and regenerations happen. It still learns nothing about content.

## Answers of the owner

1. **Username:** kept. The server finds the account by it and rate-limits per account.
2. **Approving pairings:** any signed-in device; the admin device can remove unwanted ones.
3. **Word list:** English only, so a passphrase works on every device.
4. **Removed device:** when it learns it was removed, it deletes only its sync data (account key,
   device key, sync state) and keeps the notes, with a hint that they are still on it.
5. **Added by the owner:** the one-time code is always shown as text too (devices without a
   camera), with a countdown of its time left.

## Changes while building (2026-10-22)

- **Argon2id stays** (owner's wish, "overkill but not done often"). The passphrase entropy goes
  through Argon2id with a random salt before HKDF; the salt and parameters sit next to the
  wrapped keyring and `/v1/prelogin` returns them. The server keeps an Argon2id hash of the auth
  key. This replaces the HKDF-only derivation of section 1.
- **The server's wrapped keyring holds only the current key.** Older keys reach devices only
  through their key boxes. Re-wrapping with the passphrase after re-encryption is then never
  needed, so no device needs the passphrase again; old keys are dropped with
  `PUT /v1/account/key-boxes`. A device that logs in with the passphrase during re-encryption
  reads old envelopes once they are re-encrypted.
- **Moving from v1 is simpler than section 9:** a protocol 2 server that opens a protocol 1
  database starts empty (and deletes the old blobs), and clients drop a stored protocol 1
  account on their next pass. Every device then sets sync up again; their notes are all local,
  so nothing is lost. There is no "Upgrade account" command.
- **Encrypted backups keep their PBKDF2 password object** (section 7 said Argon2id): the user now
  chooses the password (and an optional hint) for each export; the format is unchanged, so older
  backups still import.
- **Lost device key → "Start over"** on Android and desktop: the app deletes the data it can't
  open and starts empty; sync or a backup refill it. Android keeps its data out of Android's
  backups and device transfer, so this only happens when data is copied by other means.
- **Fingerprint / PIN on Android** (`androidx.biometric`, fingerprint or screen lock) guards
  adding a device, regenerating, removing devices and handing over or taking the admin role; a
  new passphrase is only shown right after regenerating, which is already guarded. Phones without
  a screen lock skip the check (the confirmation dialogs remain). The Linux desktop asks for the
  fingerprint (fprintd) or the login password (PAM) for the same actions.
- The exact endpoints and messages are in `spec/SYNC.md` ("Server and accounts", "Pairing", "Key
  rotation") and `spec/CRYPTO.md` ("Accounts (protocol 2)").

## Changes by the owner (2026-10-23)

- **Any device removes any other device, except the administrator device.** Only the
  administrator device is protected (it can't be removed by anyone), so a stolen device still
  can't lock the owner out, but a lost phone can be removed from any other device. Regenerating
  and handing over the role stay with the administrator device. This replaces "only it may
  remove devices" in section 5 and answer 2.
- **Claiming the role at passphrase login.** The login with the recovery passphrase offers to
  make the new device the administrator device right away (the client runs the takeover with
  the same auth key); off by default, so the role still never moves silently.
- **Naming in the apps:** "administrator" instead of "admin". The protocol keeps its field
  names (`adminDevice`, `admin_device`).
