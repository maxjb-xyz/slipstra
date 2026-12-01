-- Accounts, email sign-in codes and devices. Secrets are stored only as SHA-256 hashes.

CREATE TABLE accounts (
  id TEXT PRIMARY KEY,
  email TEXT NOT NULL UNIQUE,
  -- SHA-256 of the vault verifier the first device derives from the profile key; lets a
  -- device holding the recovery code prove it without the server learning the key.
  vault_verifier_hash TEXT,
  created_at INTEGER NOT NULL
);

CREATE TABLE email_codes (
  email TEXT PRIMARY KEY,
  code_hash TEXT NOT NULL,
  expires_at INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  sent_at INTEGER NOT NULL
);

CREATE TABLE devices (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts (id),
  name TEXT NOT NULL,
  os TEXT NOT NULL,
  -- Base64 X25519 public key; the profile key is wrapped to it on approval.
  public_key TEXT NOT NULL,
  -- pending: signed in by email, waiting for approval. approved: may sync. revoked: signed out.
  status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'revoked')),
  wrapped_key TEXT,
  token_hash TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL,
  approved_at INTEGER,
  approved_by TEXT
);

CREATE INDEX devices_account ON devices (account_id);
