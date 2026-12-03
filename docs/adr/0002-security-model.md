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
- Local IPC is restricted to the same user (socket permissions plus peer-credential check; named pipes reject remote clients and have an explicit DACL for the current user only).

## Sign-in and device approval (decided 2026-12-01)

1. **Email code.** The person enters their email and gets a 6-digit code from Resend. Codes last 10 minutes, allow 5 tries, and are stored only as a hash bound to the address. Each address also gets at most 10 codes and 20 wrong guesses a day (`MAX_DAILY_SENDS`, `MAX_DAILY_FAILURES` in `apps/api/src/auth.ts`), so guessing across many fresh codes stops at about 20 in a million a day. The tradeoff: someone who knows the address can use up its wrong guesses and block new sign-ins for that address until the next day; computers already signed in aren't affected.
2. **First computer.** It creates the account, makes the profile key and shows the recovery code once. It registers a vault verifier (derived from the profile key) whose hash lets the recovery code approve devices later.
3. **Every other computer** starts as `pending`. The email code proves the address, not the right to read the vault. A pending device can only read its own status.
4. **Approval** (changed 2026-12-03). The new computer makes a random 8-character **approval code** (like `K7Q2-M9XD`, 40 bits) and shows it; it never sends it anywhere. The person types it on a computer that's already approved. Both computers stretch the code with Argon2id (64 MiB, salted with the new computer's public key) into an approval key and use it for two HMAC-SHA256 tags (`crates/vault/src/approval.rs`):
   - the **device tag**, which the new computer publishes with its public key. The approving computer checks it before wrapping anything, so the server can't substitute a key of its own;
   - the **wrap tag**, which the approving computer appends to the wrapped profile key (`<wrapped>.<tag>`). The new computer checks it before using the key, so the server can't hand it a profile key of its own.

   A typed code that's wrong is caught on the approving computer and nothing is sent. The server only ever sees the tags; testing one guess against them costs a 64 MiB Argon2id run, so trying all 2^40 codes would take thousands of core-years. This replaces the 6-digit fingerprint comparison, which a malicious server could grind a matching key for. The fingerprint is still shown in Devices and Settings for reference. The approving computer wraps the profile key to the new computer's key; the server stores only the wrapped blob, and deletes it as soon as the new computer reports it has the key (`POST /v1/devices/me/key-received`).

   The server refuses to approve a computer that published no device tag, and refuses a wrapped key with no wrap tag: computers on an older app have to update first.

   Device keys are **hybrid**: X25519 plus ML-KEM-768 (aws-lc-rs). The wrapping combines both shared secrets with HKDF-SHA256, X-Wing style, so a wrapped key copied from the server today can't be opened later by a quantum computer, and a flaw in ML-KEM still leaves X25519 standing. Details and wire format: `crates/vault/src/device.rs`. The X25519 secret stays in the OS keychain; the 2400-byte ML-KEM secret (too big for Windows Credential Manager) is in `keys/device-pq-key` in the data folder, encrypted under a key derived from the X25519 secret.

   Computers that signed in before hybrid keys (X25519-only public key) migrate themselves on their next refresh: they add an ML-KEM half, register the hybrid public key (`PUT /v1/devices/me/public-key`, which only accepts a hybrid key with the same X25519 half and never while a wrapped key waits for pickup), and ask the server to delete any wrapped key it still holds. Approving computers refuse to wrap to an X25519-only key; that computer has to update first. Wrapped keys in the old X25519-only format can still be opened.
5. **Recovery.** With no other computer, the recovery code rebuilds the profile key locally and proves it to the server with the verifier.
6. **Revoke** signs a device out, deletes its wrapped key and closes its sync connection. Removing an **approved** computer also changes the profile key (decided 2026-12-03, `crates/vault/src/keyring.rs`), because the removed computer still knows the old one:
   - The removing computer makes the next **epoch**: a new random profile key, with the old one moved into the **keyring**. The keyring is stored on the server encrypted under the new key, so any computer or recovery code holding the current key can still read older data. Data already synced stays where it is, under its old key; the removed computer could already read it.
   - Everything written from then on is encrypted under the new key. Ciphertexts carry their epoch (format 2: `0x02 | epoch | nonce | ct`, epoch bound into the AAD); epoch-0 data keeps format 1. Item keys and blob ids stay derived from the epoch-0 key, so last-writer-wins per item carries on.
   - The new key is wrapped to every other approved computer in the same request, which also sets the new epoch, keyring and recovery verifier. The server applies it in one D1 batch, only if the account is still at the epoch the remover started from. A computer picking up a rotated key accepts it only if the keyring continues the one it has (it holds this computer's current key under the same epoch), which proves the sender knew the old key.
   - Approved computers that couldn't be given the key (on an older app, or still waiting to pick up their first key) go back to waiting for approval and show a new approval code.
   - The person gets a **new recovery code**; the old one stops working.

   Denying a computer that was never approved doesn't change the key. Removing a computer is not a cure for a computer that's still compromised: it only stops future data reaching it.

**Device tokens** expire after 90 days without use (`TOKEN_IDLE_MS`): the server revokes the computer on its next request, and it has to sign in and be approved again. The last use is recorded at most once a day.

Device tokens are random 32-byte bearer tokens stored as hashes on the server. On the device, the token, the device key and the profile key live in macOS Keychain or Windows Credential Manager. On Linux they're in a user-only file for now (Secret Service later).
