<p align="center"><img src="art/frog.svg" width="120" alt=""></p>
<h1 align="center">Kaeru</h1>

Kaeru copies large files on Windows so that a copy goes on where it was: after a crash, a restart, an unplugged drive or a full disk. *Kaeru* is Japanese for *to return*, and for *frog*.

What works today: copying and moving, with a queue, a history, a window, an icon beside the clock and a command line, backups with every version, sealed backups somewhere else, the same folder on several computers, sending files and the clipboard between them, your folders on your phone, a vault with a real lock, a door for AI agents that asks you first, checking files and folders, finding duplicates, seeing who uses a file, how healthy your disks are, removing drives, hiding folders, and a history of what you copied. [What else is planned](docs/product.md) is not in the program yet, and nothing in it pretends to be.

## What it does

- **Goes on after an interruption.** Every few seconds it makes sure that the data is really on the disk, and only then notes how far it is. After a crash it checks the end of what is there and goes on from that point.
- **Never shows half a file.** A copy has a hidden name of its own until it is whole. What was there before stays untouched until then.
- **Moves without risk.** An original is removed only after its copy was read again from the disk, compared, and has its final name.
- **Keeps every version.** A backup is a folder for each date with ordinary files in it, readable on any computer without Kaeru. What did not change takes no room. Jump from date to date, find a file, and bring it back beside the one you have or where it was. Before the first one starts you see how many GB there are, how fast the drive really is and how long it takes.
- **Keeps a sealed copy far away.** S3 storage of any provider, a server with `ssh`, or a folder on another disk. Everything is locked on this computer before it leaves, and nothing is sent twice, even if a large file changed only a little. Before it starts you see how many GB there are and how many days they take on your line. It waits on a metered connection. Any date, or a single file of it, comes back with your password, on a new computer too, and without Kaeru as well: `Read me.txt` and a small program lie beside it.
- **Keeps folders the same on your computers.** They talk straight to each other in your own network, sealed, without an account or a server. Connect them once with a code, share a folder, and see how many GB go which way and how long that takes before you press Start. What is replaced is kept as an old version, and what was changed on two computers is kept twice. It is off until you turn it on. This part also runs on a Mac, and on a Linux server that is always there.
- **Sends something once.** Drop files on the window, choose a computer, and they are on their way. The other side is asked first and says where they go. Nothing there is replaced, and after a break it goes on where it was. What you copied goes the same way: with a click, or by itself between computers where you switch that on. What looks like a password never goes by itself.
- **Opens your folders on your phone.** The phone needs no app: its browser opens a page of this computer, only in your own network and sealed. Point its camera at a picture once. You choose the folders and what may be done in each: look and fetch, also bring files, or change everything. Photos, films and music play right there, several files come as one archive, and a file on its way goes on after a break. Backups can be opened too, date by date, only to look and fetch. It is off until you turn it on.
- **Locks what is private.** A vault is a folder in which everything is sealed with your password, every name too. Look at pictures, films, PDF files and texts right in the window, without anything readable on the disk. Other programs get a copy that goes back in when you save, and away when you lock. It locks by itself when nobody uses it or the screen is locked, and waits if a program still has something open. It has the format of Cryptomator, so its free apps open it on phones too.
- **Waits for drives and for room.** Unplug a USB drive in the middle of a copy: it waits, and goes on by itself when the drive is back.
- **Keeps disks fast.** One copy at a time on each hard disk, up to two on an SSD. A drive can have rules of its own that hold for every copy and backup: how fast at most, one thing at a time, read everything again.
- **Remembers a copy.** Give it a name, and one click starts it again, whatever letters its drives have today. If one of them is not connected, it says which.
- **Says how your disks are.** Healthy, or something to look after, or copy everything off it now, with the reason: what the disk says itself, how worn and how warm it is, and which errors Windows noted in the last 30 days. A disk that says nothing is shown as unknown, and not as healthy.
- **Checks what is there already.** The SHA-256 and BLAKE3 of any file, compared with what its download page promised. A whole list such as `SHA256SUMS`. Two folders against each other, by size and time or byte by byte. A check only reads.
- **Finds what is there twice.** Files with the same content in any folders and drives, compared byte for byte by their BLAKE3 sums, the largest first, with the room they take. It only shows them and deletes nothing.
- **Says who is in the way.** Which programs use a file, a folder or a whole drive, and one click to close them. A program without a window is only ended after a second click.
- **Removes drives safely.** Kaeru pauses its own copies first and goes on when the drive is back. If Windows says no, you see why.
- **Puts folders out of sight.** Drop a folder, and Explorer does not show it any more. One click brings it back, and it is hidden again when Kaeru starts, the screen is locked, Windows ends or nobody is there, as you like. This is order and no lock; the lock is the vault.
- **Lets AI agents help, and asks you first.** Claude Code and other programs that speak MCP can look into the folders that you choose, check files, and ask for a copy, a move or a backup. You read in the window what would happen, and nothing starts before your yes. They never see what is in a file, your clipboard or your vaults, and nothing there deletes anything. Everything they did is in a list. It is off until you turn it on.
- **Has again what you copied.** Texts, links, pictures and files, found by typing a few letters, in a small list that `Win+Shift+V` opens over any program. It is off until you turn it on, stays on this computer, and is sealed for your Windows account. What password managers copy is left out, and what looks like a password is hidden.
- **Asks about names that are taken,** at the end, while everything else goes on. Or it follows a rule: keep, replace, keep the newer one, keep both.

## The three programs

| Program | What it is |
| --- | --- |
| `Kaeru.exe` | the window and the frog beside the clock |
| `kaeru-service.exe` | does the copying; it starts by itself when it is needed and ends when nothing is left to do |
| `bin\kaeru.exe` | the command line: `kaeru help` shows everything |

```
kaeru copy D:\models F:\backup --verify
kaeru list
kaeru pause 3
kaeru hash model.gguf --sum 8ec1b926…
kaeru compare D:\models F:\backup\models --content
kaeru copy D:\photos F:\ --save "Photos to F"
kaeru saved start "Photos to F"
kaeru drives
kaeru rule F: --limit 60 --verify
kaeru duplicates D:\photos F:\ --from 10
kaeru who F:\backup
kaeru eject F: --pause
kaeru backup estimate D:\work F:\Kaeru
kaeru backup new D:\work F:\Kaeru --every 60
kaeru backup restore 1 latest work\plan.docx --to D:\back
kaeru offsite estimate D:\work --at ssh://me@server/~/backup
kaeru offsite new D:\work --at ssh://me@server/~/backup --every 1440
kaeru offsite restore 1 latest work\plan.docx --to D:\back
kaeru vault new D:\Private
kaeru vault add 1 D:\letters --bin
kaeru vault lock
kaeru sync on
kaeru sync code
kaeru sync share D:\work Laptop
kaeru send D:\film.mp4 --to Laptop
kaeru send --clipboard --to Laptop
kaeru phone on
kaeru phone share D:\photos --may add
kaeru phone code
kaeru agents on
kaeru agents share D:\work
kaeru agents share F:\archive --may change
```

An agent finds Kaeru with this in its settings, where its MCP servers are. The window shows it with the right path to copy:

```
"kaeru": { "command": "C:\\…\\Kaeru\\bin\\kaeru.exe", "args": ["mcp"] }
```

`Kaeru.exe --background` starts without a window. *Start with Windows* and *Kaeru in Explorer's menu* ("Paste with Kaeru" in a folder, "Check with Kaeru" on a file, "See who uses it" on both) are switches in the settings, and both are off until you turn them on. `Kaeru.exe --clean-up` takes them out of Windows again and shows every folder that Kaeru has hidden.

Its notes are in `%LOCALAPPDATA%\Kaeru`. It sends nothing anywhere and opens no network port. Only sync and the page for phones do, when you switch them on, and they talk only to computers and devices that you let in with a code. An offsite backup talks only to the place you gave it.

## On a Mac

There Kaeru keeps folders the same, with your Windows computers and with other Macs, sends files and texts to them (`kaeru send help`), has the page for phones (`kaeru phone help`), makes offsite backups (`kaeru offsite help`), and has vaults (`kaeru vault help`). Nothing else yet: no window, no copying, no backups on a drive. Put `kaeru-service` into a folder and `kaeru-cli` as `kaeru` into a folder `bin` inside it.

```
kaeru sync on
kaeru sync code                 shows a code; type it on the other computer
kaeru sync take 1 ~/work
kaeru sync start 1
```

Its notes are in `~/Library/Application Support/Kaeru`. It does not start by itself after a restart: any `kaeru sync` starts it. If Windows' firewall holds Kaeru back, show the code on the Mac and type it on the Windows computer.

## On a Linux server

A server or a small box at home is always on, so your folders meet there, also when your other computers are never on at the same time. There Kaeru does the same as on a Mac, starts with the system, and comes back after a crash. One file, `kaeru-linux.tar.gz`, has everything for x86-64 and ARM64:

```
tar xzf kaeru-linux.tar.gz && cd kaeru
sudo ./install.sh /srv/files /srv/photos      runs as you, and gets into these folders only
kaeru sync on
kaeru sync code                               shows a code; type it on the other computer
```

`sudo ./install.sh /another/folder` lets it into one more, `sudo ./install.sh` brings a newer version, and `sudo ./install.sh remove` takes it away.

Or as a container, 12 MB with nothing in it but Kaeru. Write your folder into `compose.yaml`, then:

```
docker compose up -d --build
docker compose exec kaeru kaeru sync on
docker compose exec kaeru kaeru sync code
```

A server can also keep its folders sealed somewhere else: `kaeru offsite help`. For a place that `ssh` reaches, let it read your keys once with `sudo ./install.sh ~/.ssh`. In the container there is no `ssh`, only S3 storage and folders.

Either way it has no rights over the system and never runs as root. [Why it is like that](docs/decisions/0013-linux-for-servers.md).

## Good to know

- A phone calls this computer, so **the firewall of Windows has to let it in**. Kaeru says when it does not, and opens the right page of the settings. The change is yours.
- If Windows' *Controlled folder access* is on, it keeps new programs from writing into Documents, Pictures and similar folders. Allow `kaeru-service.exe` in Windows Security to copy into them.
- Read [what it does not do](docs/limitations.md) before you rely on it.
- [How fast it is](docs/benchmarks.md), measured. `kaeru bench FROM TO` measures your own disks with files of its own.

## Build it

Rust 1.100 or newer and Node 24 or newer.

```
cd apps/desktop && npm ci && npm run check && npm test && npm run build && cd ../..
cargo build --release --workspace
```

Put `Kaeru.exe` and `kaeru-service.exe` from `target\release` into one folder, and `kaeru-cli.exe` as `kaeru.exe` into a folder `bin` inside it. With the GNU toolchain `WebView2Loader.dll` has to be beside `Kaeru.exe` too.

On a Mac and on Linux: `cargo build --release -p service -p cli`. For programs that run on every Linux, build for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`, and put both into one file with `packaging/linux/pack.sh`.

## Check it

```
cargo test --workspace
```

The tests make their own files in the folder for temporary files. They kill the program at every single step of a copy and look whether everything still arrives. Sync is tried with two and three copies on this computer that talk over `127.0.0.1`, with random changes and sudden ends. The page for phones is attacked over its real sealed line, also only on `127.0.0.1`. On a Mac and on Linux test `platform`, `link`, `sync`, `portal` and `cli`; the rest is only there on Windows. To try moves between two real drives, set `KAERU_TEST_DRIVE` to a folder on another drive that tests may use.

[How it is built](docs/architecture.md) · [Why it is built like that](docs/decisions/)
