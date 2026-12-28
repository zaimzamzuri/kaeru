# 8. The clipboard history is sealed by Windows and heard by the service

**Accepted.** The history is off until it is turned on. Then a hidden window in the service hears that something was copied, waits 120 milliseconds until the program is done with it, and reads it once. Every entry is sealed with Windows' own data protection (`CryptProtectData`) for this Windows account before it is written. The time, the size and whether an entry is pinned stay readable. Everything else, also from which program it came, is under the seal.

**Why.** A key of our own would have to lie somewhere, and whoever reads the history could read the key. Windows ties its key to the account. There is no cryptography of our own in Kaeru.

**What follows.**

- Another account on the same computer cannot read the history, and neither can somebody who takes the disk without the password of the account. A program that runs as the same user can: it could read the clipboard itself, too.
- After a move to another computer, or after an administrator resets the password, old entries may not open any more. They are left out of the list and go when the whole history is deleted.
- Marks with which programs ask to be left alone are followed: `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore` and `CanIncludeInClipboardHistory`. On top of that there is a list of programs of which nothing is kept.
- Events say only that something has changed, never what. Nothing that was copied is in a log.
- Files are kept as names and never as copies. Taken from the list they are copied, never moved.
- Nothing is typed for the user. An entry goes into the clipboard, and Ctrl+V puts it where it is wanted.
- Tests run in a window station of their own, which has a clipboard of its own. They stop at once if they find themselves at the clipboard of the user.
