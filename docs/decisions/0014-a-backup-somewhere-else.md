# 14. A backup somewhere else is sealed, and opens without Kaeru

**Decided on 2026-12-30.**

A backup on a drive beside the computer is gone with the house. So Kaeru can keep a second one far away: in S3 storage of any provider, on a server that `ssh` reaches, or in a folder, for example of a NAS. It is a backup of its own with its own dates, and does not need the first one.

**It cannot be ordinary files.** Somebody else owns the disk there, so everything is sealed before it leaves the computer. Every byte goes over the internet, so nothing goes twice.

```
Read me.txt                    what this is, and how to get everything back by hand
restore.py                     the same as a small program
kaeru.json                     the number of this backup, and the public key
key.age                        the secret key, sealed with the password
dates/2026-12-30_14-30-05.age  one date: where the parts of its list are
packs/3f/3f9c….age             the parts of all files and lists, about 16 MB together
```

**The sealing is `age`,** a published format with its own free program, and not something of ours. With that program, `zstd` and the password everything can be opened when Kaeru does not exist any more. `Read me.txt` says how.

**Lists are treated like files.** They name every file, its checksums and its parts, and are cut, packed and sealed in the same way. So a day on which little changed sends little of its list. From the lists alone another computer learns everything, and can go on with the backup without sending anything twice.

**Nobody can put something under it.** Whoever knows the public key can seal as well, also the owner of the place. So every date has a mark (HMAC with SHA-256) whose key follows from the secret one. A date without the right mark is not taken, and from the date on every file is named by its checksum.

**This computer can write, and not read.** Sealing needs only the public key. The password is asked for when something is brought back, and it is stored nowhere. Without it nobody can open the backup, not even Kaeru. That is said before the backup is made, and it has to be typed twice. For the day on which it is forgotten there is a recovery key, a line of text for paper or a safe.

**Nothing goes twice.** A file is cut where its content says so, into parts of about 1 MB. A part that is there already, in an older version, under another name or in another folder, is not sent. In a large file that changed a little only a few parts are new. Parts are packed with `zstd` if that makes them smaller.

**A date counts when its list is there.** First all parts, then the list. A run that was interrupted leaves parts that no list knows; the next run uses them and goes on where it was. The name of every file there is the SHA-256 of what is in it, so it can be checked without the password.

**Old dates go last,** only after a new one is there, and by the same rules as in every other backup. A pack goes when no date needs anything in it any more: this computer cannot open it to take out the rest. If the place knows dates that this computer does not know, nothing is removed.

**A place that cannot be reached is not an empty one.** Kaeru looks for the number of the backup before every run. If another one answers, or none where there was one, it stops and says so.

**Links and permissions.** On a Mac and on Linux a list also says who may read, write and start a file, and where a link leads. Links are made last when something is brought back, so nothing is written through them. Who owned a file is not kept: on another computer that would be somebody else.

**It waits when bytes cost money.** On a metered connection it does not begin by itself, and stops if the connection becomes one. On battery it goes on, unless the user says otherwise. Both can be changed for each backup, and "back up now" always goes. Only Windows says whether a connection is metered.

**What it does not do.** It is not a copy of what you have now, but of what you had: for folders that are the same everywhere there is sync. Google Drive, OneDrive and Dropbox are left out, because they need an application that is registered with each of them.
