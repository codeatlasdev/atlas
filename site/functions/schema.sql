-- D1 schema for the waitlist (database: atlas-waitlist, binding: DB).
-- Apply:  wrangler d1 execute atlas-waitlist --remote --file site/functions/schema.sql
CREATE TABLE IF NOT EXISTS waitlist (
  email      TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL,
  lang       TEXT,
  topics     TEXT NOT NULL DEFAULT ''   -- comma-separated: windows, linux, macos-intel, mobile-link ('' = release notes only)
);
-- Existing databases (the CREATE above is a no-op there):
--   wrangler d1 execute atlas-waitlist --remote --command "ALTER TABLE waitlist ADD COLUMN topics TEXT NOT NULL DEFAULT ''"


-- Fixed-window rate limit keyed by a salted hash of the client IP (no raw IPs stored).
CREATE TABLE IF NOT EXISTS rate_limit (
  bucket       TEXT PRIMARY KEY,
  count        INTEGER NOT NULL,
  window_start INTEGER NOT NULL
);

-- Private reports (POST /api/report) and the opt-in usage signal (POST /api/usage). No address is stored in either.
-- AUTOINCREMENT: the number of a deleted report is never given to another one.
CREATE TABLE IF NOT EXISTS reports (
  number      INTEGER PRIMARY KEY AUTOINCREMENT,
  key_hash    TEXT NOT NULL UNIQUE,  -- SHA-256 of the sender's random code: idempotency and the right to delete
  fingerprint TEXT NOT NULL,
  kind        TEXT NOT NULL,
  version     TEXT NOT NULL,
  os          TEXT NOT NULL,
  arch        TEXT NOT NULL,
  channel     TEXT NOT NULL,
  note        TEXT NOT NULL,
  parts       TEXT NOT NULL,         -- JSON [{id,text}]: untrusted text, shown as text only
  created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS reports_created ON reports (created_at);

CREATE TABLE IF NOT EXISTS usage (
  id          TEXT NOT NULL,
  week        INTEGER NOT NULL,      -- weeks since 1970, set by the server: at most one row per id and week
  version     TEXT NOT NULL,
  os          TEXT NOT NULL,
  arch        TEXT NOT NULL,
  channel     TEXT NOT NULL,
  milestones  TEXT NOT NULL,         -- comma-separated
  received_at INTEGER NOT NULL,
  PRIMARY KEY (id, week)
);
CREATE INDEX IF NOT EXISTS usage_received ON usage (received_at);
