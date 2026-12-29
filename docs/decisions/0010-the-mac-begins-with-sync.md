# 10. The Mac begins with sync, on the command line

**Decided on 2026-12-29.**

The same `crates/sync` runs on Windows and on macOS, without a line of its own for the network or for who has the newer version. What differs is in `crates/platform`. Copying, backups, the clipboard and the window stay Windows only, and the service on a Mac says so when it is asked for them.

**What is different on a Mac**

- The door between the programs is a socket in Kaeru's own folder, which only this user can open.
- Changes come from FSEvents. It does not always say what was in a folder that went, so Kaeru looks that up in its list.
- `F_BARRIERFSYNC` keeps the order of what is written without emptying the whole disk's memory for every file. The database uses the strong kind.
- The key of the computer is an ordinary file for this user only, as with `ssh`. Kaeru leaves the keychain alone: a program that is not signed would ask for it again after every update.
- Links, pipes and files that are only in iCloud are left out.

**Why sync first.** It is the only part that needs a second computer to be of any use. Copying on a Mac would need its own way around the system's cache, and measurements, before it could promise what it promises on Windows.
