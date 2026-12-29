# 9. The same folder on several computers, without a server

**Decided on 2026-12-29.** It replaces the plan to look after another sync program.

Computers that know each other talk straight to each other. There is no account, no server in between and no central copy.

**Nothing listens before the user switches it on.** From then on Kaeru takes connections on port 22837, and only from near addresses: the same network, or a private tunnel. Windows asks once about its firewall. Kaeru changes nothing in the firewall by itself.

**Being found is not being trusted.** In the network a Kaeru answers "who is there" with a mark, a port and whether a code is shown right now, and nothing else. That can be switched off. Two computers come to know each other only by a code of twelve letters that one of them shows for five minutes. It works once, and after five wrong tries it is gone.

**No cryptography of our own.** The line is the [Noise protocol](https://noiseprotocol.org), through the library `snow`: `XXpsk3` with the code the first time, `IK` with the keys of both computers from then on. The key of a computer is sealed for its Windows account.

**The user sees first how much it is.** A shared folder is offered, the other side says where it goes, and both compare their lists. The window shows how many GB go in each direction, how fast the line really was, how long it takes, which files are different on both sides, and what would be replaced. Nothing is copied before *Start*.

**Nothing is lost.**

- What a change replaces or removes goes to `.kaeru\old` in the folder, with the date, for 30 days or as long as the user wants.
- When a file was changed on two computers, the newer one keeps the name. The other one gets a second name beside it, on all computers.
- A folder that is not there, or a drive that is another one now, is *missing*. Its files do not count as removed. That is what the small mark in `.kaeru` is for.
- After a sudden end every list is compared anew, and files go on where they were.

**Who has the newer version** is not a question of clocks. Every file carries how often each computer has changed it. Only when two have changed it without knowing of each other does the time decide which one keeps the name.

**One program for one folder.** A folder of OneDrive is refused unless the user insists, and so are folders inside one another, whole Windows drives, the folder of the user and folders on network drives.

**Why not another program.** For the same reasons as with [backups](0006-backups-of-our-own.md): one window, one list of what happens, and the care for sudden ends that was here already.

**What it costs.** Both computers have to be on at the same time. There is no way through the internet without a private tunnel such as a VPN.
