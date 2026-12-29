-- Folders that are backed up again and again. What a backup holds is on its drive, not here: `dates` is only what was seen
-- there the last time.
CREATE TABLE backups (
  id INTEGER PRIMARY KEY,
  token TEXT NOT NULL,
  name TEXT NOT NULL,
  roots TEXT NOT NULL,
  folder TEXT NOT NULL,
  wishes TEXT NOT NULL,
  created INTEGER NOT NULL,
  -- When it was tried the last time, when it worked the last time, and what was wrong if it did not.
  tried INTEGER,
  done INTEGER,
  problem TEXT NOT NULL DEFAULT '',
  dates TEXT NOT NULL DEFAULT '[]'
);
ALTER TABLE jobs ADD COLUMN backup INTEGER;
ALTER TABLE jobs ADD COLUMN plan TEXT NOT NULL DEFAULT '{}';
-- Which lines of the last list are still true, one bit for each. So an hourly look at 100,000 files writes 12 KB.
ALTER TABLE jobs ADD COLUMN same BLOB;
ALTER TABLE jobs ADD COLUMN same_files INTEGER NOT NULL DEFAULT 0;
ALTER TABLE jobs ADD COLUMN same_bytes INTEGER NOT NULL DEFAULT 0;
-- The BLAKE3 of the whole file.
ALTER TABLE items ADD COLUMN sum BLOB;
-- Where its content is, if not at its own place: a path in the backup.
ALTER TABLE items ADD COLUMN origin TEXT;
