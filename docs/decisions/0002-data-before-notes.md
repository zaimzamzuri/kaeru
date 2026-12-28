# 2. First the data, then the note

**Decided.** The database (SQLite, WAL, `synchronous=FULL`) never says that something is safe before the disk was told to write it and has said yes. Segments of 32 MB have BLAKE3 sums, and the end of what is there is read again before a copy goes on.

**Why.** After a crash the file and the note about it can disagree. If the note is always the more careful one, the worst that happens is that a few seconds are copied again.

**What follows.** A flush costs time, so it comes at most every three seconds or 2 GB. On the disks that were measured this cost little or nothing, see [benchmarks](../benchmarks.md).
