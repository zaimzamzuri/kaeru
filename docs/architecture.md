# How Kaeru is built

```
 Kaeru.exe             bin\kaeru.exe
 window, frog          command line
      \                    /
       lines of JSON through a named pipe
       (elsewhere a socket), open for this user only
                |
       kaeru-service.exe
       crates/engine     queue, copying, notes (SQLite)
       crates/sync       other computers (only when switched on)
       crates/portal     the page for phones (only when switched on)
       crates/offsite    sealed backups somewhere else (only when there is one)
       crates/vault      folders with a real lock (only when there is one)
       crates/platform   Windows, macOS, Linux: files, disks, clipboard
```

| Folder | What is in it |
| --- | --- |
| `crates/platform` | everything that is particular to a system, in `windows`, `macos` and `linux`, what the last two share in `unix`, and nearly all unsafe code |
| `crates/engine` | the jobs: `scan` finds files, `run` works on a job, `copy` moves bytes, `store` keeps notes, `engine` decides what runs |
| `crates/sync` | the same folder on several computers, and what is sent once: `hub` looks after everything (`hub/send` files, `hub/clip` the clipboard), `greet` and `line` are the sealed line, `scan` sees what changed here, `tally` decides, `pull` fetches |
| `crates/portal` | the page for phones: `hub` looks after everything, `door` is the web server, `guests` knows who is let in, `places` keeps everybody inside the shared folders, `put` takes files in, `page` is what the phone shows |
| `crates/vault` | folders with a real lock: `keys` and `file` are the format, `tree` is where everything lies, `moves` brings things in and out, `lent` looks after copies for other programs, `hub` opens and locks |
| `crates/offsite` | sealed backups somewhere else: `hub` looks after everything, `run` makes a date, `back` brings files home, `notes` knows what is there, `list` is what a date says, `store` are the kinds of places, `place` is what lies there for people |
| `crates/link` | the pipe and its messages |
| `crates/service` | the program that owns the jobs |
| `crates/cli` | the command line and `kaeru bench` |
| `apps/desktop` | the window (React) and its program (Tauri) |
| `packaging/windows` | the portable ZIP and the installer, both made by `pack.mjs` |
| `packaging/linux` | the installer for systemd and the files for a container |
| `packaging/notices.mjs` | collects the licences of everything that Kaeru is built from |

## One large file

1. The room for the whole file is reserved under a hidden name, `.<job>-<file>.kaeru`, in the folder where the file will be.
2. Three threads work side by side: read, sum up, write. Blocks are 8 MB. Every 32 MB get a BLAKE3 sum of their own. Reading and writing go past Windows' cache where the drive allows it. If source and target are on the same hard disk, it fills all its memory first and then writes, so that the head of the disk does not jump.
3. At most every three seconds or 2 GB comes a **point**: the file is flushed to the disk, and only then "safe up to here", with the sums, goes into the database, which is flushed as well.
4. When all is written: size and time of the original are compared once more, on request the whole copy is read again and compared, then it gets its times, attributes and extra streams.
5. In one step the hidden file gets its real name. If that name was taken meanwhile, it asks.

After a sudden end the last two segments before the point are read again and compared with their sums. If they are damaged it goes back further, in the worst case to the beginning. If the original has changed, it begins anew.

Files up to 4 MB are copied in groups of 64, with one flush of the notes for each group.

## A backup

It is a job like any other, so the queue, pauses, crashes, drives that go and full disks need nothing of their own. [Decision 6](decisions/0006-backups-of-our-own.md) shows what lies on the drive.

1. `scan` compares every file with the list of the last date: path, size, time. What is the same is only a mark in a bitmap. A file with another name but the same number, size and time was renamed and is not copied.
2. `run` copies the rest into `.kaeru\new`, reads every copy again and keeps its BLAKE3 sum. Only names without a rule about them count: `leave.rs` knows what stays out.
3. `run/backup.rs` puts the date together: hard links for everything that did not change, older versions of what could not be read, a look whether all of it is there, the list, and then the two steps that make it count.
4. `engine/backups.rs` starts what is due, and removes old dates as `keep.rs` says. A date that goes is renamed first, so half of one is never seen as a date.

`estimate.rs` counts the files and copies some of them to the drive and back to measure it. A check reads a date and compares it with its list. What is damaged is noted in `backup.json`, and the next run copies it again.

## A backup somewhere else

`crates/offsite` has a database for each backup with what is there already. [Decision 14](decisions/0014-a-backup-somewhere-else.md) shows what lies at the place, and why it opens without Kaeru.

1. `run` compares every file with the last date by size and time, reads what is new, and cuts it where its content says so. A part whose BLAKE3 sum is known is not sent again.
2. New parts are packed, sealed with the public key and sent, about 16 MB at a time. Only what has arrived is noted, so a run that was cut goes on there.
3. The list of the date is cut and sent in the same way. The small file in `dates` comes last, and with it the date counts.
4. Old dates go by the rules of `keep.rs`, then the packs that no date needs. Every seventh day it looks whether all packs are still there.
5. `back` asks for the password or the recovery key, checks the mark of the date, and fetches only the packs that are needed. Every file is compared with its BLAKE3 sum before it gets its name.

`store` has three kinds of places behind one small set of steps: a folder, a server (the system's own `ssh` with `sftp`) and S3. The hub tries again by itself after longer and longer breaks.

## The same folder on several computers

`crates/sync` has a database of its own, `sync.db`: what is in every shared folder here, and what the others said about theirs. [Decision 9](decisions/0009-the-same-folder-on-several-computers.md) says who may do what.

1. `scan` looks at everything once and then only at what Windows names. New files are read for the sums of their blocks. A change counts when the file has been quiet for three seconds.
2. Every change gets the next number of the list. The other side gets what is new since the number it knows, so after a break nothing is told twice. If a list was lost it gets a new name, and everything is told once more.
3. `tally` compares what is here with what the others have, and `decide` says for one name: nothing, only take over the name or the time, or fetch it. How often each computer changed the file tells which version is newer.
4. `pull` fetches: up to sixteen small files at a time, and a large one beside them. Every block is compared with its sum. Blocks that are here already, in an older version or under another name, are not fetched. The finished part gets its times, is flushed, and then gets its name in one step.
5. Before anything changes in the folder, its mark `.kaeru\folder.json` is looked at: only the drive with this very folder counts.

Everyone fetches for themselves, and nobody writes on another computer. An answer never contains a path from outside the folder: every name is checked on the way in and on the way out.

**Names.** Between computers a path is always written `a\b`, with an ä as one letter. Two names are the same when they are the same in small letters. On the drive a file keeps the name that it has there: for Windows and Linux an ä of one letter and an ä of two are different names, for a Mac they are one. For Linux `A.txt` and `a.txt` are different names too. `platform::TWO_WAYS` and `platform::TWO_CASES` say what holds here, and of two such files the second is named and left alone.

**Finding each other.** First a question goes to everybody in the network. If that finds nobody, each of the 254 addresses around is asked once: while Windows' firewall holds Kaeru back, an answer only gets in from where the question went.

For tests `KAERU_LISTEN=127.0.0.1:0` lets it listen on this computer only and look for nobody.

## Sent once

[Decision 12](decisions/0012-sent-once.md) says who may do what. A parcel goes through `counting → asked → going → done`, or ends as `refused` or `stopped`.

1. The sender counts, keeps the list of files with size and time in `sync.db`, and offers it. Everything goes over the line that is there already.
2. The other side answers when its user says yes. It fetches the list, page by page, and checks every name in it: no `..`, and no names that Windows cannot have.
3. Everything is put into `.kaeru-<number>` in the folder where it will be, hidden: twelve small files at a time, six on a hard disk, and large ones one after the other, four pieces of 2 MB ahead. Every 64 MB come a flush and a note.
4. Then each file or folder gets its real name in one step, one that is not taken.

The clipboard is a `sync::Clipboard`. On Windows it is the watch that the history uses too, and it runs if either of them is wanted. On a Mac it is `pbcopy` and `pbpaste`. A Linux server has none, and says so when a line begins.

## The page for phones

[Decision 11](decisions/0011-a-page-for-the-phone.md) says who gets in. Every request goes the same way through `door.rs`, and stops at the first thing that is not right:

1. The address it comes from is one of a home network, and there are not too many at once.
2. It calls this computer by its own address or name. If it changes anything, it comes from Kaeru's own page.
3. The device is let in. Only the page itself, which holds nothing of the user, is there for everybody.
4. The folder is shared, and this device may do that there.
5. `places.rs` turns the path into a real one, refuses `..`, links, devices and Kaeru's own folder, and looks at the end where it really leads.

**Files that come** arrive in pieces of 4 MB, each with its SHA-256, into `.kaeru\page` of the shared folder. Every 64 MB are made safe on the disk and noted. After a break the phone asks how far it is and goes on there. At the end the file gets its time and then its name, in one step.

**Files that go** are read in small pieces while they are sent, so their size does not matter for the memory. An archive is packed while it is sent. A file from a backup is compared with its BLAKE3 sum on the way, and if it is damaged, the download fails instead of looking whole.

Copying is not done here. It becomes a job like every other one, with a queue, points and a history.

For tests `KAERU_LISTEN=127.0.0.1:0` keeps the page on this computer too.

## What was copied

`platform::Watch` hears that the clipboard has changed, `engine/clips.rs` decides whether it is wanted, seals it and keeps it in `clips\clips.db`, a database of its own beside the notes. What is larger than 256 KB is a sealed file beside it. The list is in memory, so a search takes no time. [Decision 8](decisions/0008-what-was-copied.md) says who can read it.

## What is there twice

`engine/twins.rs` asks as little as it can: the same size, then no two names of one and the same file, then three samples of 64 KB, and only what is still alike is read as a whole for its BLAKE3 sum.

## Saved copies, rules and disks

`engine/saved.rs` keeps a copy with its name in the settings, and for every path the number that Windows gave the drive. So it finds the drive again when its letter has changed.

A `Rule` belongs to a drive and not to a copy. `Engine::pace` takes the lowest limit of the job and of all its drives, and a copy that runs hears of a change at once (`Pace` in `copy.rs`). With a limit less is written at once, so that it flows.

`platform::disks` asks each disk what it says of itself, and Windows' log for errors with it. It opens a disk without any right to read or write it, and needs no administrator. [Decision 16](decisions/0016-how-a-disk-is.md) says when a disk counts as healthy.

## AI agents

An agent starts `kaeru mcp`. That program speaks the Model Context Protocol over its own input and output, today's version and the older ones, and passes every question on to the service. It decides nothing.

`crates/agents` decides. `scope.rs` finds the place that is meant, with the same code that keeps phones inside their folders. `tools.rs` answers what is only looking, and makes a `Wish` of everything else: what Kaeru would do, and the same in words. `hub.rs` keeps the wish until the user has answered in the window, looks once more whether it is still the same, and only then asks the engine. What is not in `tools.rs` cannot be asked for. [Decision 17](decisions/0017-agents-ask.md)

## Hidden folders

`engine/hide.rs` keeps a list with the drive, the path and the number that Windows gave the folder. It changes a folder only if all three fit. If another folder has the name now, it asks. `platform::Moments` says when the screen is locked, Windows ends or nobody is there, and runs only while somebody wants to know.

## States of a job

`queued → scanning → running → completed`, or `problems` when some files could not be copied.
On the way: `stopping → paused`, `waiting_device`, `waiting_space`, `waiting_answer`, `cancelled`, `failed`. `State::may_become` in `crates/engine/src/model.rs` holds every allowed step.

## Where the notes are

`link::Home` says it for all three programs: first `KAERU_DATA`, then a folder `data` beside `Kaeru.exe`, then `%LOCALAPPDATA%\Kaeru`. It names two folders. `data` holds what may travel, and `own` what only this account on this computer can open. In an installed Kaeru they are the same. In a portable one `own` is `data\pc-…`. [Decision 18](decisions/0018-a-folder-or-an-installer.md)

## The pipe

One JSON value on each line. `{"id":1,"cmd":"jobs","args":{}}` gets `{"id":1,"ok":[…]}` or `{"id":1,"error":"…"}`. After `listen` come events such as `{"event":"job","job":{…}}`. Windows lets nobody but the same user and the system open it, and nobody from another computer. The other side checks who made the pipe before it says anything.

## When the service runs

It is started by whoever needs it. It ends 20 seconds after nobody is connected and nothing is left to do. A backup that comes by itself keeps it running, and so do sync and the page for phones. While the frog is beside the clock it stays, and sleeps without waking up as long as nothing happens.

`kaeru-service stay` is for systemd and containers: it never ends by itself, and what goes wrong goes to the one who started it instead of `service.log`. When the system asks it to end, everything is closed in order; the second time it ends at once.
