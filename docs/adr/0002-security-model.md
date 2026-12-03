# ADR 0002: Security model

Status: accepted, 2026-12-01. The personal vault and sign-in are built (Phase 2b); the org-managed scope lands in Phase 5.

## Two key namespaces from day one

| Namespace             | Encrypted with                                                            | Who can read it                                                   | Used for                                                                   |
| --------------------- | ------------------------------------------------------------------------- | ----------------------------------------------------------------- | -------------------------------------------------------------------------- |
| **Personal vault**    | The user's profile key, held only on their devices                        | The user's devices only. Not Cloudflare, not an employer          | Everything a person syncs for themselves                                   |
| **Org-managed scope** | An org key held by the org, plus signed plaintext metadata for compliance | The org's console (the org Durable Object) and the user's devices | Golden setups, drift state, migrations, on/offboarding of company machines |

A managed device can hold both. Items an org pushes or must audit live in the org scope; the person's own items stay in their vault, and the org cannot read them. Drift is computed from org-scope data and signed device metadata (app ids, versions, setting hashes), never from the personal vault. The app shows clearly which items the org can see.

## Other rules

- TLS to the API uses rustls on aws-lc-rs and offers the hybrid post-quantum key exchange X25519MLKEM768 first (`crates/account/src/tls.rs`). Every program that connects installs that provider at startup.
- Everything is encrypted on the device (XChaCha20-Poly1305) before it leaves. The hub sees opaque item keys, clock stamps and ciphertext only.
- Device keys live in the OS keychain. New devices are approved from an existing device or with a recovery code.
- Public setup pages are a separate, stripped, unencrypted copy of what the person chose to share.
- Passwords are never synced. SSH keys sync only by explicit per-key opt-in.
- Every Plan has a dry run; apply takes a snapshot first and can roll back.
- The agent runs as the user. Admin actions go through a small signed helper with a fixed allow list.
- Local IPC is restricted to the same user (socket permissions plus peer-credential check; named pipes reject remote clients, explicit per-user DACL in Phase 1).

## Sign-in and device approval (decided 2026-12-01)

1. **Email code.** The person enters their email and gets a 6-digit code from Resend. Codes last 10 minutes, allow 5 tries, and are stored only as a hash bound to the address.
2. **First computer.** It creates the account, makes the profile key and shows the recovery code once. It registers a vault verifier (derived from the profile key) whose hash lets the recovery code approve devices later.
3. **Every other computer** starts as `pending`. The email code proves the address, not the right to read the vault. A pending device can only read its own status.
4. **Approval.** On a computer that's already approved, the person checks that both screens show the same six digits (a fingerprint of the new device's whole public key), then approves. The approving computer wraps the profile key to that key; the server stores only the wrapped blob, and deletes it as soon as the new computer reports it has the key (`POST /v1/devices/me/key-received`).

   Device keys are **hybrid**: X25519 plus ML-KEM-768 (aws-lc-rs). The wrapping combines both shared secrets with HKDF-SHA256, X-Wing style, so a wrapped key copied from the server today can't be opened later by a quantum computer, and a flaw in ML-KEM still leaves X25519 standing. Details and wire format: `crates/vault/src/device.rs`. The X25519 secret stays in the OS keychain; the 2400-byte ML-KEM secret (too big for Windows Credential Manager) is in `keys/device-pq-key` in the data folder, encrypted under a key derived from the X25519 secret.

   Computers that signed in before hybrid keys (X25519-only public key) migrate themselves on their next refresh: they add an ML-KEM half, register the hybrid public key (`PUT /v1/devices/me/public-key`, which only accepts a hybrid key with the same X25519 half and never while a wrapped key waits for pickup), and ask the server to delete any wrapped key it still holds. Approving computers refuse to wrap to an X25519-only key; that computer has to update first. Wrapped keys in the old X25519-only format can still be opened.
5. **Recovery.** With no other computer, the recovery code rebuilds the profile key locally and proves it to the server with the verifier.
6. **Revoke** signs a device out, deletes its wrapped key and closes its sync connection.

Device tokens are random 32-byte bearer tokens stored as hashes on the server. On the device, the token, the device key and the profile key live in macOS Keychain or Windows Credential Manager. On Linux they're in a user-only file for now (Secret Service later).
