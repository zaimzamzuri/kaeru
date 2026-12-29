# 6. Backups of our own, made of ordinary files

**Decided on 2026-12-29.** It replaces the plan to look after another backup program.

A backup is a folder. Every date in it is a folder with ordinary files, as they were then. Nobody needs Kaeru to read them.

```
E:\Kaeru\Documents
  Read me.txt                      what this is, and how to take something out by hand
  2026-12-29 14.30\Documents\…     everything as it was
  2026-12-29 15.30\Documents\…
  .kaeru\                          hidden: the list of each date with checksums, and what is being made
```

**What did not change takes no room.** It is one file on the disk with a name in every date (a hard link). Drives that cannot do that, such as exFAT, hold only what is new in each date, and the list says where the rest is.

**A date counts when all of it is there.** It is made in a hidden folder. Then the list is written, with a checksum of every file and one of the list itself. Then the folder gets its name, and then the list. The program can end between any two of these steps: the next run finishes the last one or goes on.

**Old dates go last.** Only after a new one is safe, and never while somebody restores from the backup or checks it. Pinned dates and the newest one always stay.

**What cannot be read is not gone.** The last version that could be read stays in the new date, and it says so.

**No cryptography of our own.** Backups are not encrypted. Whoever needs that puts them on a drive that is, for example with BitLocker.

**Why not another program.** Its files could only be read with it, its window and its messages would be another world, and Kaeru already had what is hardest: copies that go on after everything that can happen.

**What it costs.** A large file in which a little changed is stored again as a whole. Backups go to drives, and not yet to other computers or into a cloud.
