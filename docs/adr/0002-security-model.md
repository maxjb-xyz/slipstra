# ADR 0002: Security model

Status: proposed, 2026-12-01 (revised after outside review). Needs confirmation before Phase 2.

## Two key namespaces from day one

| Namespace             | Encrypted with                                                            | Who can read it                                                   | Used for                                                                   |
| --------------------- | ------------------------------------------------------------------------- | ----------------------------------------------------------------- | -------------------------------------------------------------------------- |
| **Personal vault**    | The user's profile key, held only on their devices                        | The user's devices only. Not Cloudflare, not an employer          | Everything a person syncs for themselves                                   |
| **Org-managed scope** | An org key held by the org, plus signed plaintext metadata for compliance | The org's console (the org Durable Object) and the user's devices | Golden setups, drift state, migrations, on/offboarding of company machines |

A managed device can hold both. Items an org pushes or must audit live in the org scope; the person's own items stay in their vault, and the org cannot read them. Drift is computed from org-scope data and signed device metadata (app ids, versions, setting hashes), never from the personal vault. The app shows clearly which items the org can see.

## Other rules

- Everything is encrypted on the device (XChaCha20-Poly1305) before it leaves. The hub sees opaque item keys, clock stamps and ciphertext only.
- Device keys live in the OS keychain. New devices are approved from an existing device or with a recovery code.
- Public setup pages are a separate, stripped, unencrypted copy of what the person chose to share.
- Passwords are never synced. SSH keys sync only by explicit per-key opt-in.
- Every Plan has a dry run; apply takes a snapshot first and can roll back.
- The agent runs as the user. Admin actions go through a small signed helper with a fixed allow list.
- Local IPC is restricted to the same user (socket permissions plus peer-credential check; named pipes reject remote clients, explicit per-user DACL in Phase 1).
