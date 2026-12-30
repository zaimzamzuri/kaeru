# 11. A page for the phone

**Decided on 2026-12-30.**

A phone opens a page of this computer in its browser. No app, no account, nothing in between. The page is off until the user switches it on, and it is not there for the internet.

**Who gets in**

- Only addresses of the home network are answered. Kaeru opens nothing in the router.
- Everything is encrypted (TLS). Nobody gives out certificates for computers in a home, so Kaeru makes its own, and its SHA-256 can be compared. A page without encryption would have been easier to open and wrong.
- A code lets one device in. It is good for five minutes and works once, and five wrong tries end it. In the picture for the camera the code stands behind the `#` of the address, and browsers do not send that part to anybody.
- After that the browser keeps a word of 256 random bits that no program in a page can read. Kaeru keeps only its checksum. Every device can be removed, and is forgotten after 30 days away.

**What they can do**

- They see the folders that the user shares, one by one. Drives with a system on them, the folders of whole users and Kaeru's own notes are refused.
- Each folder has its own right: look and fetch, also bring files, or change everything. Each device has one too, and the smaller one counts. Both are looked at again for every request, also in the middle of a long download.
- Nothing is overwritten and nothing is deleted. What is removed goes to the Recycle Bin. Windows deletes what its bin cannot take, without a word, so Kaeru listens along and stops it before that. Then the file stays in `.kaeru\old` for 30 days, as does what is replaced.
- Backups are only read. Bringing something back to its old place stays with the window.

**What files cannot do.** A web page or a drawing with a program in it would run as if it came from Kaeru. So only pictures, films, music, texts and PDFs are shown, with rules that allow no programs at all, and everything else is only ever saved.

**The firewall.** A phone calls this computer, and Windows may forbid that. Kaeru reads the rules, says what it finds and opens the right page of the settings. It never changes them.

**Why a web server of our own.** It is a small part on top of `hyper` and `rustls`, which do the difficult work. A finished file server would have brought its own users, its own rights and its own way of copying beside Kaeru's.
