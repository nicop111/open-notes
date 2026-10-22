# 0011 – Recovery passphrase, device pairing and an admin device

- Status: proposed (idea by the owner, worked out by Claude; nothing built yet)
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

**a) Scan a QR code (the normal way)**

1. Either device opens "Add device" and creates a **pairing**:
   - A signed-in device uses `POST /v1/pairings`.
   - A new device uses an unauthenticated, rate-limited endpoint with the username.
   - The server returns `{pairingId, expiresAt}` and the pairing lives **2 minutes**.
2. That device shows a QR code
   `opennotes-pair:1?server=<url>&id=<pairingId>&secret=<32 random bytes, base64url>`.
   - The secret never goes to the server.
   - A phone usually shows the code and the new device scans it. A PC without a camera works the
     other way round: it shows the code and the phone scans it.
3. The new device sends its public key and device name with
   `HMAC-SHA256(secret, publicKey ‖ deviceName)`.
4. The signed-in device:
   - checks the HMAC, so the server can't slip in its own key;
   - asks "Add *Pixel 8*?";
   - on yes, seals the account key to the new public key.
5. The server creates the device and its token and hands both to the new device.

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
  anything, and it can't plant its own device, thanks to the pairing HMAC and the key boxes.
- **Naming:** the existing `admin` flag of `/v1/account` (server operator, invites) is renamed
  `serverAdmin` so the two can't be confused.

### 6. Local confirmation

Showing a new passphrase, regenerating, removing devices and handing over or taking the admin
role need a local check first:

- **Android:** `BiometricPrompt` with fingerprint or device credential (androidx.biometric, no
  Play services).
- **Windows:** Windows Hello.
- **macOS:** Touch ID or the login password.
- **Linux:** there is no common API, so a confirmation dialog for now. polkit could come later.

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
  - Adding a device is one scan, with no password typed.
  - The passphrase is needed only when every device is gone.
  - Forgetting it is harmless while one device is signed in.
- **Cost:**
  - New crypto: X25519, key boxes, pairing, key versions on envelopes, an HKDF-only account
    derivation.
  - New server tables (device public keys, key boxes, pairings, admin device) and endpoints.
  - A resumable re-encryption job in the sync engine (shared Rust core).
  - Camera QR scanning on Android without Play services (CameraX + ZXing core).
  - QR display on desktop.
  - New test vectors: passphrase → keys, key boxes, pairing HMAC.
- **Spec:** `SYNC.md` "Accounts and keys" and the account endpoints get rewritten, and `CRYPTO.md`
  gets "Recovery passphrase", "Device keys" and "Key boxes" sections. The local password
  wrap is removed from `CRYPTO.md`. Open question 1 ("key rotation") is answered.
- **Server metadata:** the server learns device public keys, which device is the admin, and when
  pairings and regenerations happen. It still learns nothing about content.

## Open questions for the owner

1. **Username:** keep it, or derive an account lookup id from the passphrase so that "server +
   passphrase" (or one QR code) is all a new device needs? Keeping it is simpler and lets the
   server rate-limit per account. Proposal: keep it.
2. **Approving pairings:** any signed-in device, or only the admin device? Proposal: any device;
   the admin can remove unwanted ones.
3. **Language of the word list:** English only, or the user's language? Proposal: English only, so
   a passphrase works on every device.
4. **Wipe on removal:** should a removed device also delete its local notes when it learns it was
   removed, or only its sync data? Proposal: only the sync data, plus a hint that the notes are
   still on it.
