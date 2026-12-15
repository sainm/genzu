CREATE TABLE IF NOT EXISTS genzu_sample_jobs (
  id TEXT PRIMARY KEY,
  ticket_hash TEXT NOT NULL,
  client TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('book','evidence')),
  chapter TEXT NOT NULL,
  phase TEXT NOT NULL CHECK(phase IN ('waiting','reading','returned')),
  draft TEXT,
  created_ms INTEGER NOT NULL,
  expiry_ms INTEGER NOT NULL
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS genzu_sample_jobs_expiry ON genzu_sample_jobs(expiry_ms);
