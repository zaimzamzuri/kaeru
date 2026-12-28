CREATE TABLE jobs (
  id INTEGER PRIMARY KEY,
  -- Part of the names of unfinished copies, so that two computers never mix theirs up on one drive.
  token TEXT NOT NULL,
  work TEXT NOT NULL,
  state TEXT NOT NULL,
  reason TEXT NOT NULL DEFAULT '',
  roots TEXT NOT NULL,
  target TEXT NOT NULL,
  options TEXT NOT NULL,
  place INTEGER NOT NULL,
  scanned INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL,
  started INTEGER,
  finished INTEGER,
  active INTEGER NOT NULL DEFAULT 0,
  kept INTEGER NOT NULL DEFAULT 0,
  history TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE items (
  id INTEGER PRIMARY KEY,
  job INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  root INTEGER NOT NULL,
  path TEXT NOT NULL,
  kind TEXT NOT NULL,
  size INTEGER NOT NULL,
  modified INTEGER NOT NULL,
  created INTEGER NOT NULL,
  attributes INTEGER NOT NULL,
  state TEXT NOT NULL,
  -- Everything before this is on the disk for certain.
  durable INTEGER NOT NULL DEFAULT 0,
  source_key TEXT,
  part_key TEXT,
  final TEXT,
  decision TEXT,
  note TEXT,
  detail TEXT
);
CREATE INDEX items_by_state ON items (job, state, id);
CREATE TABLE segments (
  item INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
  number INTEGER NOT NULL,
  sum BLOB NOT NULL,
  PRIMARY KEY (item, number)
) WITHOUT ROWID;
CREATE TABLE events (
  id INTEGER PRIMARY KEY,
  job INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  at INTEGER NOT NULL,
  kind TEXT NOT NULL,
  text TEXT NOT NULL
);
CREATE INDEX events_by_job ON events (job, id);
CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
