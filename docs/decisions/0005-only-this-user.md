# 5. Only this user, only this computer

**Decided.** The programs talk through a named pipe. Its rules let in the same user and the system, and nobody from another computer. The side that connects checks who made the pipe. There is no network port and no token in a file.

**Why.** The service can copy, replace and remove whatever its user can. A port on `127.0.0.1` would be open for every program of every user of the computer, and for web pages that try their luck.

**What follows.** Other programs of the same user can control Kaeru, just as they could change the files themselves. A page for the phone, if it comes, will be a door of its own with its own rules.
