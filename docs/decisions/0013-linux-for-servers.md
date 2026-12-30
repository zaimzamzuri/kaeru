# 13. Linux is for servers, and gets no rights

**Decided on 2026-12-30.**

A server or a small box at home is always on. That makes it the place where the folders of all your computers meet. So the first Kaeru for Linux has no window: the same service, the same command line, the same sync, sending and page for phones as on a Mac.

**One program for every Linux.** Both programs are linked with musl and need nothing of the system they run on. One pair works on Debian, Alpine or a NAS, and in a container without anything else in it. There is one for x86-64 and one for ARM64.

**It stays, and somebody else watches it.** `kaeru-service stay` never ends by itself, writes what goes wrong to where it was started, and ends in order when the system asks. systemd or Docker start it again after a crash or a restart. Kaeru has no watchdog of its own.

**Nothing that was not named**

- It never runs as root. The installer refuses that.
- With systemd it sees no home folder and can write only into its notes and the folders that were named. It has none of the special rights of the system. The container has no rights either, a file system that nobody can write to, and no shell.
- The whole drive, `/home`, `/etc` and the like cannot be named.
- Installing opens nothing. The network comes with `kaeru sync on`, the page for phones with `kaeru phone on`.

**What is different on Linux**

- inotify listens to single folders, not to everything below one. Kaeru asks for each, and for new ones as they come. If the system allows no more, it looks at everything regularly instead and says so.
- `A.txt` and `a.txt` are two files there, and one on Windows. Of such a pair the first stays, and the second is named and left alone. An ä of one letter and an ä of two are treated the same way.
- A file whose name begins with a dot is hidden, and there is no other mark for it. The date when a file was made cannot be set.
- A server has no clipboard. It says so to the other computers, and they do not send it anything that was copied.
- In a container Kaeru sees an address that nobody else can use. `KAERU_ADDRESS` tells it the right one.

**What it cannot do yet.** Copying jobs and backups are only there on Windows. A backup of a Windows computer that ends on a server is the next step of this.
