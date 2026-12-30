# What Kaeru is meant to become

One quiet program for the files on your own computers. It grows in parts, and each part has to be finished before the next one begins.

| Part | State |
| --- | --- |
| Copy and move large files so that nothing is lost and a copy goes on after an interruption | **done, version 0.1** |
| Checksums of files, lists of checksums, comparing two folders | **done** |
| See which program holds a file, close it, remove drives safely | **done**; the last step of a removal was not tried with a real drive yet |
| Clipboard history with search, pictures and pinned entries | **done** |
| Report about duplicates, hidden folders | **done** |
| Backups with every version, restore and an estimate of the time | **done**, our own ([decision 6](decisions/0006-backups-of-our-own.md)); to drives of this computer |
| The same folder on your own computers | **done**, our own ([decision 9](decisions/0009-the-same-folder-on-several-computers.md)); tried between Windows and a Mac, and between Windows and Linux |
| Sync on a Mac | **done**, on the command line ([decision 10](decisions/0010-the-mac-begins-with-sync.md)) |
| A page for the phone | **done**, off until it is switched on ([decision 11](decisions/0011-a-page-for-the-phone.md)); not tried with a real phone yet |
| Sending files and the clipboard once to another of your computers | **done**, on a Mac only texts of the clipboard and only by hand ([decision 12](decisions/0012-sent-once.md)) |
| Sync, sending and the page for phones on a Linux server | **done**, with systemd or as a container ([decision 13](decisions/0013-linux-for-servers.md)) |
| Sealed backups somewhere else: S3 storage, a server with `ssh`, another folder | **done**, our own on the published format `age` ([decision 14](decisions/0014-a-backup-somewhere-else.md)); not tried with a real S3 provider yet |
| A vault with a real lock, in the format of Cryptomator | **done** ([decision 15](decisions/0015-a-vault.md)); without a virtual drive |
| Saved copies, rules for a drive, how healthy a disk is | **done** ([decision 16](decisions/0016-how-a-disk-is.md)) |
| AI agents that look, check, and ask for copies and backups | **done**, with the Model Context Protocol, off until it is switched on ([decision 17](decisions/0017-agents-ask.md)) |
| A portable folder and an installer for Windows | **done** ([decision 18](decisions/0018-a-folder-or-an-installer.md)); not signed yet, and not tried on a USB drive between two computers |

## What it will not be

- no replacement for Explorer
- no virus scanner and no protection against ransomware by watching programs
- nothing that needs an account or a server of somebody else

## Rules that hold for every part

1. What the window says is what happened. No made-up progress, no "done" before it is done.
2. Nothing that belongs to the user is removed before its replacement is safe.
3. Nothing changes in Windows without being asked for, and everything can be taken back.
4. Nothing leaves the computer without being asked for.
5. Whatever takes long says how long. Backups and folders in step show before they begin how many GB there are and how many days that takes at the speed that was measured, and they correct it while they run. As long as nothing was measured, they say that instead of guessing.
