# 15. A vault is a folder of sealed files, in a format that others open too

**Decided on 2026-12-30.**

*Hidden folders* are order and no lock. A vault is a lock: whoever has the disk, but not the password, learns neither what is in the files nor how they and their folders are called.

**The format is that of Cryptomator** (vault format 8), and not something of ours. It is published and was reviewed by others, and its free programs for Windows, Mac, Linux, Android and iOS open the same folder. So a vault does not depend on Kaeru: `Read me.txt` in every vault says what else opens it. The code that reads and writes it is our own, with ciphers from libraries that many use (AES-GCM, AES-SIV, scrypt). It was tried in both directions with Cryptomator's own program.

**Each file is sealed on its own.** So a backup, a sync or a cloud takes only what changed, and Kaeru's own backups and sync take a vault along without ever seeing what is in it. That is also what can be seen from outside: how many files there are, about how large they are, and when they were changed.

**There is no virtual drive.** One needs a driver of somebody else in the core of Windows, or Windows' own way for web folders, which stops at 50 MB and is slow. Instead the window shows what is in the vault: pictures, films, sounds, PDF files and texts, straight from memory. Nothing readable of them is written to the disk.

**Other programs get a copy.** Word cannot look into a vault. So it gets a readable copy in a folder of Kaeru that only this user can open. What is saved there goes into the vault within seconds. When the vault is locked, the copy is deleted. Backups, sync and the page for phones know this folder and leave it out. Programs, and links that start one, are not opened like this: take them out first.

**It never tears a file away.** If a program still has a copy open, the vault waits, says which program that is, and locks as soon as it is closed. After a crash a copy that nobody changed is deleted at once. A changed one waits for its vault to be opened, so that nothing is lost.

**It locks by itself:** after 15 minutes without use, when the screen is locked, and always when Kaeru ends or the computer starts again. Both can be changed for each vault. What locking means: the keys are gone from memory, and the window forgets what it showed.

**In, checked, and only then away.** A file that is put in gets a hidden name, is read again and compared, and then gets its name. The originals stay, unless the user wants them in the Recycle Bin afterwards. Then they go only when all of it is safe. A crash at any point leaves the old state or the new one, and never half a file.

**A password and a key.** The password is stored nowhere. For the day on which it is forgotten there is a recovery key as a line of text. It is offered right after a vault was made. Another password does not change it. Cryptomator writes the same key as words; its lists of words have a licence of their own, so ours looks different and works only in Kaeru.

**What it does not protect from.** While a vault is open, every program of this user can ask Kaeru for what is in it, and can read the copies. Against somebody who has taken over the account, or sits at the computer while the vault is open, no vault helps. [What else it does not do](../limitations.md).
