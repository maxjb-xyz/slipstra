-- Public setup pages: a copy of the parts of a setup someone chose to share, unencrypted on
-- purpose. Only app ids, extension ids, look, settings, Steam games and tool names; never
-- files, paths or config values (the API checks every item).

CREATE TABLE setups (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts (id),
  title TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  -- The checked items, as JSON.
  items TEXT NOT NULL,
  item_count INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE INDEX setups_account ON setups (account_id);
CREATE INDEX setups_updated ON setups (updated_at);
