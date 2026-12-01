# ADR 0002: Security model (proposed default)

Status: proposed, 2026-12-01. Needs confirmation before Phase 2.

- End-to-end encryption. Each Profile has a random key; changes and blobs are encrypted on the device (XChaCha20-Poly1305) before upload. The server sees an opaque per-item key, the clock stamp and ciphertext only.
- Each device has its own keypair in the OS keychain. New devices are approved from an existing device or with a recovery code.
- Business plans add an org escrow key so IT can migrate and offboard without the employee; this is disclosed in the app. Console drift and inventory use non-secret metadata only.
- Public setup pages are a separate, stripped, unencrypted copy of what the person chose to share.
- SSH keys sync only by explicit per-key opt-in. Passwords are never touched.
- Every Plan has a dry run; apply takes a snapshot first and can roll back.
- The agent runs as the user; admin installs go through a small signed helper with a fixed allow list.
