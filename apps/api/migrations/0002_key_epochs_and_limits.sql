-- Profile key epochs: removing an approved computer changes the profile key. The keyring holds
-- the earlier keys, encrypted under the current one (crates/vault/src/keyring.rs).
ALTER TABLE accounts ADD COLUMN vault_epoch INTEGER NOT NULL DEFAULT 0;
ALTER TABLE accounts ADD COLUMN keyring TEXT;

-- Published by a computer waiting for approval: an HMAC of its public key under a key derived
-- from the approval code it shows (crates/vault/src/approval.rs). Not secret.
ALTER TABLE devices ADD COLUMN approval_tag TEXT;

-- Set once the computer's app understands key epochs: only those are handed a new key when
-- the key changes; the rest go back to waiting for approval.
ALTER TABLE devices ADD COLUMN key_epochs INTEGER NOT NULL DEFAULT 0;

-- Device tokens stop working after 90 days without use.
ALTER TABLE devices ADD COLUMN last_seen_at INTEGER;

-- Daily limits per address on sign-in codes sent and wrong codes entered.
ALTER TABLE email_codes ADD COLUMN day_start INTEGER NOT NULL DEFAULT 0;
ALTER TABLE email_codes ADD COLUMN day_sends INTEGER NOT NULL DEFAULT 0;
ALTER TABLE email_codes ADD COLUMN day_failures INTEGER NOT NULL DEFAULT 0;
