# 0002 – Always-on local encryption with a data key

- Status: decided
- Date: 2026-10-18 (implemented in Android at commit 5bebce2)

## Context

Version 0.1 had per-note locking. Notes, the search index and attachments were otherwise stored
in plain form.

## Decision

Every installation has a random 256 bit data key. All local data is encrypted with it; the key is
protected by the platform's secure key store so the app opens without a password. An optional
encryption password wraps the same key for backups, new devices and future sync. Per-note locks
were removed. Details: [CRYPTO.md](../CRYPTO.md).

## Consequences

- Every client needs a platform key store (Android Keystore, Apple Keychain/Secure Enclave,
  Windows DPAPI/TPM, Linux Secret Service, WebCrypto non-extractable keys).
- The password-wrapped key is the basis for joining sync (see [SYNC.md](../SYNC.md)).
