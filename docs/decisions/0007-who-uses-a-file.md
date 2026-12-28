# 7. Three questions to find out who uses a file

**Accepted.** Windows has no single answer to "who uses this folder". Kaeru asks three times and puts the answers together:

1. **The list of everything that is open** (`NtQuerySystemInformation`), read once, about 0.3 seconds for the whole computer. It knows folders, working folders and whole drives, but only programs of this user.
2. **The Restart Manager**, 128 files with one question and six questions side by side. It knows services and loaded program files too, but no folders. Only where somebody new is found, each half is asked about again until the file is known.
3. **The one file or folder that was named** (`FileProcessIdsUsingFileInformation`), exact and for every program, but with 24 milliseconds for each question too slow for more.

**Why.** Asking for each file with the third way alone would take four minutes for 10,000 files. The first way alone misses services.

**What follows.**

- The first question goes through a call that Microsoft may change. If it fails, the search says so instead of saying that nobody uses the file.
- Some handles keep whoever asks waiting. They are asked about on a thread that can be left alone.
- Handles of other programs are never closed. A program is closed as with its own cross, or ended after a second click, and only if it was just found and is still the same one: its number and its start time are looked at again right before.
- Parts of Windows, services, Explorer and Kaeru itself are named, but there is no button to end them.
- A drive is removed the way Windows wants it: Windows is asked, and it can say no. Nothing is forced. When it says no, its own note about who was in the way is shown.
