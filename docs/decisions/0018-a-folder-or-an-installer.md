# 18. A folder that travels, and an installer

**Decided on 2026-12-31.**

Some want a program in the start menu, and some want a folder that they can take along. Kaeru comes both ways, with the same programs in it.

**A folder called `data` makes it portable.** If it lies beside `Kaeru.exe`, all notes go there and nowhere else. The ZIP has that folder and the installer has not. There is no switch for it that could be set wrongly, and whoever wants to change it moves a folder. Where `KAERU_DATA` is set, that counts first.

**What travels, and what does not.** Settings, history, saved copies and the list of backups belong to the folder and go along. What was copied, the passwords for offsite backups, the key of this computer and who was let in with it are sealed by Windows for one account on one computer. Nobody can open them elsewhere, and that is what the seal is for. So each computer has a folder of its own for them, `data\pc-…`. On a computer that Kaeru has not seen before, the clipboard history, sync, the page for phones and the door for agents are off, as they are after an installation.

The other way would have been a password for the whole folder that has to be typed at every start. That protects no better than the vault, and it is in the way every day.

**The drive with Kaeru on it.** Windows gives many USB drives another number on every computer. A backup or a saved copy on the drive that Kaeru itself is on is therefore noted as "the drive of this Kaeru".

**For this user only.** The installer goes to `%LOCALAPPDATA%\Programs\Kaeru`, needs no administrator, and changes nothing that others on the computer would see. It puts one entry into the start menu. Everything that starts by itself or listens is switched on later in the settings, and not here.

**An update may come in the middle of a copy.** The installer asks Kaeru to end with `Kaeru.exe --quit`. Every copy notes how far it is, the programs are replaced, and it goes on. If Kaeru does not end within 30 seconds, nothing is replaced.

**Everything can be taken back.** The uninstaller shows every folder that Kaeru has hidden, takes its entries out of Windows, and removes only the files that it has put there. What Kaeru remembers stays, unless that is ticked. Backups and vaults are ordinary folders of the user and are never touched.

**NSIS and no MSI.** It makes one small file, installs without an administrator, and its script can be read. The ZIP is made by `pack.mjs` without any other program, and the same programs always give the same ZIP.

**Not signed yet.** Windows says that it does not know who made the file. The SHA-256 sums lie beside both files.
