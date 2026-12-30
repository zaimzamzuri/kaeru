<div align="center">

<a href="https://zaimzamzuri.my/kaeru/"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/hero-dark.svg"><img src=".github/readme/hero-light.svg" width="860" alt="Pull the plug. Your copy goes on. A frog carries 100 GB over a pond. The drive is pulled out, the frog waits, and goes on at 50 percent. Without Kaeru the copy begins again."></picture></a>

**A time machine for your files, and a safe place when malware comes.<br>Copies go on after a crash, a pulled drive or a full disk.** Free, without an account, on your own computers.

**[Website, with things to try](https://zaimzamzuri.my/kaeru/)** · **[Download](#download)** · [Time machine](#a-time-machine-for-your-files) · [Malware](#a-safe-place-when-malware-comes) · [Sync](#one-pond-for-everything-that-is-yours) · [Phone](#your-folders-on-your-phone-without-an-app) · [Vault](#a-lock-that-hides-even-the-names) · [AI agents](#your-ai-agent-asks-you-say-yes) · [Command line](#the-command-line)

<a href="https://github.com/zaimzamzuri/kaeru/releases/latest"><img src="https://raw.githubusercontent.com/zaimzamzuri/zaimzamzuri/badges/kaeru.svg" alt="The newest version"></a> [![CI](https://github.com/zaimzamzuri/kaeru/actions/workflows/ci.yml/badge.svg)](https://github.com/zaimzamzuri/kaeru/actions/workflows/ci.yml)

</div>

<!-- why: made by readme-art/usp/readme.py -->
<p align="center"><a href="https://zaimzamzuri.my/kaeru/#plug"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/why-1-dark.svg"><img src=".github/readme/why-1-light.svg" width="268" alt="Pull the plug. It goes on. After a crash, a pulled drive or a full disk, a copy goes on where it was."></picture></a> <a href="https://zaimzamzuri.my/kaeru/#dates"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/why-2-dark.svg"><img src=".github/readme/why-2-light.svg" width="268" alt="A time machine for your files. Jump to any day, and bring back one file or everything."></picture></a> <a href="https://zaimzamzuri.my/kaeru/#malware"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/why-3-dark.svg"><img src=".github/readme/why-3-light.svg" width="268" alt="A safe place when malware comes. A sealed copy far away. What was scrambled comes back whole."></picture></a></p>
<!-- /why -->

> **Portable or installed.** Unpack one folder and carry it on a USB drive, or take the installer. Neither needs an administrator. Everything that starts by itself or talks to the network is off until you turn it on.

<sub>帰る, *kaeru*, is Japanese for *to return*. 蛙, *kaeru*, is a frog.</sub>

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-01-dark.svg"><img src=".github/readme/band-01-light.svg" width="860" alt=""></picture>

## Download

| | | |
|:---|:---|:---|
| **Windows, portable** | [Kaeru-portable.zip](https://github.com/zaimzamzuri/kaeru/releases/latest/download/Kaeru-portable.zip) | Unpack, start `Kaeru.exe`. Its settings, history and saved copies stay in its folder |
| **Windows, installer** | [Kaeru-setup.exe](https://github.com/zaimzamzuri/kaeru/releases/latest/download/Kaeru-setup.exe) | In the start menu, only for you. An update may come in the middle of a copy: it goes on afterwards |
| **Linux server** | [kaeru-linux.tar.gz](https://github.com/zaimzamzuri/kaeru/releases/latest/download/kaeru-linux.tar.gz) | Sync, phone page, sealed backups and vaults. x86-64 and ARM64, with systemd or as a [container](#on-a-linux-server) |
| **Mac** | [kaeru-mac.tar.gz](https://github.com/zaimzamzuri/kaeru/releases/latest/download/kaeru-mac.tar.gz) | The same as on Linux, for Apple silicon, on the [command line](#on-a-mac) |

<sub>Windows 10 and 11. Windows warns at the first start, because it does not know the maker yet: compare the file with [SHA256SUMS.txt](https://github.com/zaimzamzuri/kaeru/releases/latest/download/SHA256SUMS.txt), then *More info*, *Run anyway*.</sub>

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-02-dark.svg"><img src=".github/readme/band-02-light.svg" width="860" alt=""></picture>

## Copies that go on

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/transfers-dark.webp"><img src=".github/img/transfers-light.webp" alt="The window of Kaeru: a copy of 212 GB that runs, one that waits for its drive, and how many GB did not have to be copied again."></picture>

<p align="center"><sub>What runs, what waits, and how many GB were kept after a stop.</sub></p>

Every few seconds Kaeru makes sure that the data is really on the disk, and only then notes how far it is. After a stop it reads the end of what is there again and goes on from that point.

- **Never half a file.** A copy has a hidden name until it is whole. What was there before stays untouched until then.
- **A move that cannot lose anything.** The original goes only after its copy was read again from the disk and compared.
- **Asks at the end.** Names that are taken wait until everything else is done.

**About as fast as Windows.** MB/s until everything is on the disk, measured on one computer on 29 December 2026:

| | Kaeru | Windows `CopyFileEx` | `robocopy /J` |
|:---|---:|---:|---:|
| NVMe SSD to itself | 565 | **578** | 484 |
| NVMe SSD to two SATA SSDs at once | **924** | 689 | 735 |
| Hard disk to itself | 51.8 | **53.2** | 35.5 |
| Hard disk to a USB hard disk | 36.9 | 36.9 | **37.4** |

<sub>[How it was measured](docs/benchmarks.md). `kaeru bench FROM TO` measures your own disks, with files of its own.</sub>

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-03-dark.svg"><img src=".github/readme/band-03-light.svg" width="860" alt=""></picture>

## A time machine for your files

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/dates-dark.webp"><img src=".github/img/dates-light.webp" alt="A backup in Kaeru: fifteen dates as lily pads, the frog sits on Tuesday, and below are the files of that day."></picture>

<p align="center"><sub>Every backup is a pad on the pond. Jump to one, and its files are there.</sub></p>

**Every date is an ordinary folder.** It opens on any computer, also without Kaeru, and what did not change takes no room. Bring back one file or everything, beside what you have now or in its old place.

**And before it starts, you know how many days it takes.** Kaeru counts the files, measures your drive or your line, and tells you: 500 GB over a line of 10 Mbit/s are 4 days and 15 hours. Switch the computer off when you like, it goes on where it was.

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/backups-dark.webp"><img src=".github/img/backups-light.webp" alt="The page Backups: one on a drive, and one far away that is half done, with the days that are left."></picture>

<p align="center"><sub>On a drive, and sealed far away: S3 storage of any provider, or a server that you reach with SSH.</sub></p>

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-04-dark.svg"><img src=".github/readme/band-04-light.svg" width="860" alt=""></picture>

## A safe place when malware comes

<a href="https://zaimzamzuri.my/kaeru/#malware"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/malware-dark.webp"><img src=".github/img/malware-light.webp" alt="Malware has scrambled the PC and the backup drive that was plugged in. The sealed copy far away is whole."></picture></a>

<p align="center"><sub>Press it, and let the malware in yourself.</sub></p>

- **Out of its sight.** S3 storage and a server have no drive letter, and your PC cannot open the sealed copy without your password.
- **The day before it came is still there.** Scrambled files that were backed up are only a new date.
- **One drive in the drawer,** one sealed copy far away: that is the surest pair.

Kaeru is no virus scanner. It does not stop malware, it brings your files back.

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-05-dark.svg"><img src=".github/readme/band-05-light.svg" width="860" alt=""></picture>

## One pond for everything that is yours

<a href="https://zaimzamzuri.my/kaeru/#pond"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/pond-dark.webp"><img src=".github/img/pond-light.webp" alt="A pond with six lily pads: your PC, a Mac, a Linux server, a phone, a backup drive and a sealed box far away. A frog carries a file to the Mac."></picture></a>

Windows, Mac and Linux keep the same folders, straight from one computer to the other. Connect them once with a code.

- **Only what changed.** 4 bytes changed in a file of 252 MB: 0.26 MB go over.
- **You see it before you press Start:** how many GB go which way, and how long that takes.
- **Old versions stay** for 30 days. Changed on two computers? Both are kept.
- **Send it once:** drop a file on the window, or send what you just copied.

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/sync-dark.webp"><img src=".github/img/sync-light.webp" alt="The page Sync: your computers around the pond, and the folders they share."></picture>

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-06-dark.svg"><img src=".github/readme/band-06-light.svg" width="860" alt=""></picture>

## Your folders on your phone, without an app

<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/hand-start-dark.webp"><img src=".github/img/hand-start-light.webp" width="250" alt="The page on the phone: the shared folders."></picture> <picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/hand-list-dark.webp"><img src=".github/img/hand-list-light.webp" width="250" alt="Photos to fetch, and a button to bring files."></picture> <picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/hand-look-dark.webp"><img src=".github/img/hand-look-light.webp" width="250" alt="A photo of a lake in the morning, on the phone."></picture></p>

Point the camera at a picture, and the browser of the phone opens your folders. Only in your own network, sealed, and only what you chose: look and fetch, also bring files, or change everything.

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-07-dark.svg"><img src=".github/readme/band-07-light.svg" width="860" alt=""></picture>

## A lock that hides even the names

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/vault-dark.webp"><img src=".github/img/vault-light.webp" alt="A vault in Kaeru: a photo is open in the window. On the disk it has a sealed name."></picture>

<p align="center"><sub>Look at pictures, films, PDF files and texts without a trace on the disk.</sub></p>

| You see | On the disk is |
|:---|:---|
| Diary.txt | `_6MBwj7v3Cw4y9lNxmZrkeK19Q-H5XalNw==.c9r` |
| contract.pdf | `e5TVixw1p7ZEiUg_-i3ue390rx0NjoRdFsqUsA==.c9r` |
| Photos | `t5hWa5_IjbVRMNysZeGwbhr3nyZAvA==.c9r` |

It has the format of [Cryptomator](https://cryptomator.org), so its free apps open it on phones too. It locks by itself.

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-08-dark.svg"><img src=".github/readme/band-08-light.svg" width="860" alt=""></picture>

## Your AI agent asks. You say yes.

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/img/asks-dark.webp"><img src=".github/img/asks-light.webp" alt="The window that waits for a yes: an agent asks to copy a folder, with where from and where to."></picture>

<p align="center"><sub>Nothing starts before you have read what would happen.</sub></p>

Agents that speak [MCP](https://modelcontextprotocol.io) can look around in the folders that you choose, check files, and ask for a copy, a move or a backup. **They never see what is in a file, and there is no tool that deletes.** Switch it on under *Settings*, then add Kaeru to your agent. The window shows this with the right path:

```json
"kaeru": { "command": "C:\\…\\Kaeru\\bin\\kaeru.exe", "args": ["mcp"] }
```

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-09-dark.svg"><img src=".github/readme/band-09-light.svg" width="860" alt=""></picture>

## The command line

Everything is there too, for people and with `--json` for programs. `kaeru help` shows it all.

```sh
kaeru copy D:\models F:\backup --verify              # goes on by itself after every stop
kaeru backup estimate D:\work F:\Kaeru               # how many GB, how fast, how long
kaeru backup new D:\work F:\Kaeru --every 60
kaeru backup restore 1 latest work\plan.docx --to D:\back
```

<details>
<summary><b>More of them</b></summary>

```sh
kaeru list
kaeru pause 3
kaeru copy D:\photos F:\ --save "Photos to F"
kaeru saved start "Photos to F"
kaeru rule F: --limit 60 --verify
kaeru hash model.gguf --sum 8ec1b926…
kaeru compare D:\models F:\backup\models --content
kaeru duplicates D:\photos F:\ --from 10
kaeru drives
kaeru who F:\backup
kaeru eject F: --pause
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

</details>

| Program | What it is |
|:---|:---|
| `Kaeru.exe` | the window, and the frog beside the clock. `--background` starts it without a window |
| `kaeru-service.exe` | does the work. It starts when it is needed and ends when nothing is left to do |
| `bin\kaeru.exe` | the command line |

### On a Linux server

A server or a small box at home is always on, so your folders meet there. One file has everything:

```sh
tar xzf kaeru-linux.tar.gz && cd kaeru
sudo ./install.sh /srv/files /srv/photos      # runs as you, and gets into these folders only
kaeru sync on
kaeru sync code                               # shows a code; type it on the other computer
```

`sudo ./install.sh /another/folder` lets it into one more, `sudo ./install.sh` brings a newer version, and `sudo ./install.sh remove` takes it away. Or as a container, 12 MB with nothing in it but Kaeru. Write your folder into `compose.yaml`, then:

```sh
docker compose up -d --build
docker compose exec kaeru kaeru sync on
docker compose exec kaeru kaeru sync code
```

A server can also keep its folders sealed somewhere else: `kaeru offsite help`. For a place that `ssh` reaches, let it read your keys once with `sudo ./install.sh ~/.ssh`. In the container there is no `ssh`, only S3 storage and folders. Either way it has no rights over the system and never runs as root. [Why it is like that](docs/decisions/0013-linux-for-servers.md)

### On a Mac

```sh
curl -LO https://github.com/zaimzamzuri/kaeru/releases/latest/download/kaeru-mac.tar.gz && tar xzf kaeru-mac.tar.gz && cd kaeru
./bin/kaeru sync on
./bin/kaeru sync code                         # shows a code; type it on the other computer
```

It keeps folders the same, sends files, and has the page for phones, sealed backups and vaults. Its notes are in `~/Library/Application Support/Kaeru`. After a restart any `kaeru sync` starts it again.

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-10-dark.svg"><img src=".github/readme/band-10-light.svg" width="860" alt=""></picture>

## Everything it does: 80 things

<details open>
<summary><b>Copies that go on</b> · 14</summary>

- **A copy goes on where it was.** After a crash, a restart, an unplugged drive or a full disk. It does not begin again.
- **Never half a file.** A copy has a hidden name until it is whole. What was there before stays untouched until then.
- **A move that cannot lose anything.** The original goes only after its copy was read again from the disk, compared, and has its name.
- **Waits for the drive.** Pull a USB drive out in the middle of a copy. When it is back, the copy goes on by itself.
- **Waits for room.** If the disk is full, it says how much is missing and goes on when there is room.
- **Asks at the end.** Names that are taken wait until everything else is done. Or a rule decides: keep, replace, keep the newer one, keep both.
- **A queue that keeps disks fast.** One copy at a time on a hard disk, up to two on an SSD.
- **Says how long.** Speed, time left and what has really arrived, not what sits in memory.
- **Reads the copy again.** On request every copy is read back from the disk and compared.
- **Copies with a name.** Save one, and a click starts it again, whatever letters its drives have today.
- **Rules for a drive.** How fast at most, one thing at a time, always read again.
- **Pause and go on.** Now, tomorrow, or after a restart.
- **Paste with Kaeru.** An entry in Explorer's menu, if you want it.
- **A history.** What was copied, when, how fast, and what could not be copied and why.

</details>

<details>
<summary><b>A time machine for your files</b> · 11</summary>

- **Every date is an ordinary folder.** Open it in Explorer on any computer, also without Kaeru.
- **Every version is kept.** Hourly, daily or by hand. You choose how many hours, days, weeks and months stay.
- **What did not change takes no room.** A hundred dates of the same photos take the room of one.
- **How many GB and how long, before it starts.** Kaeru counts the files, measures your drive and tells you.
- **Jump from date to date.** Look into any of them, find a file, and bring back one or everything.
- **Back to the day before malware came.** Scrambled files are only a new date. The ones before it stay.
- **Beside or where it was.** A file comes back into a new folder, or into its old place after you saw what would be replaced.
- **Pin a date.** It stays, whatever the rules say.
- **Checks itself.** A check reads a date and compares every file with its sum. What is damaged is copied again.
- **Leave things out.** By name or by folder.
- **Says when it does not help.** A backup on the same disk, a drive that is missing, a backup that is late: you hear about it.

</details>

<details>
<summary><b>A sealed copy far away</b> · 10</summary>

- **S3 storage, a server with SSH, or another disk.** You choose the place, and it stays yours.
- **Locked before it leaves.** With the open format age. Nobody at that place can read it.
- **A safe place when malware comes.** S3 storage and a server have no drive letter, and Kaeru notices when something in the backup was changed.
- **How many days it takes.** Kaeru measures your line and says it before you start.
- **Nothing is sent twice.** Large files are cut where their content says so, and only new parts go.
- **Waits on a metered connection.** And on battery, if you like.
- **Your line stays usable.** Set how many megabits it may take.
- **A recovery key.** Keep it in a drawer. It opens the backup if the password is gone.
- **Opens without Kaeru.** A guide and a small program lie beside the backup.
- **On a new computer too.** Open it with the password and bring back any date, or a single file.

</details>

<details>
<summary><b>The same folders everywhere</b> · 8</summary>

- **Windows, Mac and Linux.** They talk straight to each other in your own network. No account, no server of somebody else.
- **Connect once with a code.** Every line is sealed with the Noise protocol.
- **GB and time before you press Start.** What goes which way, and how long it takes.
- **Only what changed.** Change 4 bytes in a file of 252 MB, and 0.26 MB go over.
- **Old versions stay.** What is replaced is kept for 30 days, or as long as you like.
- **Changed on two computers?** Both versions are kept, and you decide.
- **Both ways, or only one.** A folder can only give, or only take.
- **A server that is always on.** On Linux with systemd or as a container of 12 MB. It never runs as root.

</details>

<details>
<summary><b>Send it once</b> · 4</summary>

- **Drop files, choose a computer.** They are on their way, and go on after a break.
- **The other side is asked.** It chooses where they go. Nothing there is replaced.
- **The clipboard goes along.** With a click, or by itself between computers where you switch that on.
- **Passwords stay.** What looks like one never goes by itself.

</details>

<details>
<summary><b>Your folders on your phone</b> · 6</summary>

- **No app.** Point the camera at a picture, and the browser opens your folders. Only in your own network, and sealed.
- **You choose what may be done.** Look and fetch, also bring files, or change everything, for each folder and each device.
- **Photos, films and music play right there.** Several files come as one archive.
- **Bring photos to the computer.** Files on their way go on after a break.
- **Look into backups.** Date by date, from the sofa.
- **Send a phone away.** One click, and it is out.

</details>

<details>
<summary><b>A vault with a real lock</b> · 6</summary>

- **Everything is sealed.** Contents and names too, with your password.
- **Look inside without a trace.** Pictures, films, PDF files and texts open in the window. Nothing readable is written to the disk.
- **Edit with any program.** It gets a copy that goes back in when you save, and away when you lock.
- **Locks by itself.** When nobody uses it, or the screen is locked. It waits if a program still has something open.
- **The format of Cryptomator.** Its free apps open your vault on phones and other computers.
- **A recovery key.** For the day when the password is gone.

</details>

<details>
<summary><b>AI agents that ask first</b> · 6</summary>

- **For every agent that speaks MCP.** Claude Code, for example. It looks around, checks files, and asks for the rest.
- **Only the folders you choose.** Look and copy from there, or also ask to put something there.
- **You say yes.** A copy, a move or a backup waits in the window until you have read what would happen.
- **Never what is in your files.** Agents see names, sizes, times and checksums. Never contents, your clipboard or your vaults.
- **Nothing there deletes.** There is no tool for it.
- **Everything is written down.** Who asked for what, when, and how it came out.

</details>

<details>
<summary><b>Little helpers</b> · 9</summary>

- **Has again what you copied.** Texts, links, pictures and files. `Win+Shift+V` opens a small list over any program.
- **Sealed for you.** The clipboard history stays on this computer. What password managers copy is left out.
- **Is my download complete?** Paste the checksum of its page. SHA-256, BLAKE3, or a whole list like `SHA256SUMS`.
- **Are two folders the same?** By size and time, or byte by byte.
- **What is there twice?** Files with the same content on all your drives, the largest first. Kaeru only shows them.
- **Who holds this file?** Which programs use a file, a folder or a drive, and one click to close them.
- **How healthy are my disks?** Healthy, look after it, or copy everything off it now, and why.
- **Removes USB drives safely.** Its own copies are paused first and go on when the drive is back.
- **Puts folders out of sight.** One click hides them from Explorer, another one brings them back.

</details>

<details>
<summary><b>Yours</b> · 6</summary>

- **Portable, or installed.** A folder that you carry on a USB drive, or an installer that needs no administrator.
- **Quiet.** Everything that starts by itself or talks to the network is off until you turn it on.
- **No account, no telemetry.** Kaeru talks to the computers and places that you name, and to nobody else.
- **A command line.** Copies, backups, sync, vaults and more, with answers for people and for programs.
- **Light and dark.** Like your system, or as you choose.
- **Leaves without a trace.** The uninstaller takes its entries out of Windows and shows every hidden folder again.

</details>

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/band-11-dark.svg"><img src=".github/readme/band-11-light.svg" width="860" alt=""></picture>

## Questions

<details>
<summary><b>Is Kaeru free?</b></summary>

Yes. There is no paid version, no account and no limit.

</details>

<details>
<summary><b>What does Kaeru mean?</b></summary>

It is Japanese. 帰る means to return, and 蛙 means frog. Both are said the same way. Your copies return to where they were, and a frog carries them.

</details>

<details>
<summary><b>What happens when I pull out the drive in the middle of a copy?</b></summary>

The copy waits. When the drive is back, it goes on by itself from the last safe point, which is never older than a few seconds. It first reads the end of what is there again, so nothing broken stays in it.

</details>

<details>
<summary><b>And when the computer crashes or loses its power?</b></summary>

The same. Every few seconds Kaeru makes sure that the data is really on the disk, and only then notes how far it is. After the restart it goes on from there.

</details>

<details>
<summary><b>Is it faster than Windows?</b></summary>

About as fast. From one NVMe SSD to two other SSDs at once it was a third faster in our measurement, on one hard disk a little slower. What you gain is every hour that you do not copy twice.

</details>

<details>
<summary><b>Can I run it from a USB drive?</b></summary>

Yes, take the portable ZIP. Its settings, history and saved copies travel in its folder. The clipboard history, passwords and connections stay sealed on each computer, because nobody should read them on another one.

</details>

<details>
<summary><b>Can I open my backups without Kaeru?</b></summary>

Yes. Every date on a drive is an ordinary folder with ordinary files. A sealed backup far away uses the open format age, and a guide with a small program lies beside it.

</details>

<details>
<summary><b>Is my backup safe when malware comes?</b></summary>

Malware scrambles what it finds. A sealed backup in S3 storage or on a server has no drive letter, and Kaeru notices when something in it was changed. Scrambled files that were backed up are only a new date: the dates before it stay, as long as your rules say. Malware that was made for exactly this could still delete there what your computer may delete, so keep one drive unplugged as well. Kaeru does not stop malware. It brings your files back afterwards.

</details>

<details>
<summary><b>Do a hundred backups need a hundred times the room?</b></summary>

No. What did not change is there only once on the drive, although you see it in every date. A large file that changed is stored again as a whole.

</details>

<details>
<summary><b>Where can a sealed backup go?</b></summary>

To S3 storage of any provider, to a server that you reach with SSH, or to a folder on another disk. It is locked on your computer before it leaves.

</details>

<details>
<summary><b>I forgot my password. What now?</b></summary>

The recovery key opens the vault or the backup. Kaeru stores neither of them. If both are gone, nobody can open it, and that includes us.

</details>

<details>
<summary><b>Does it need the internet?</b></summary>

No. Your computers and your phone talk straight to each other in your own network. Only a sealed backup far away uses the internet, and only to the place that you named.

</details>

<details>
<summary><b>Does it work on Mac and Linux?</b></summary>

Sync, sending, the page for phones, sealed backups and vaults do, on the command line. The window, copying and backups on a drive are for Windows.

</details>

<details>
<summary><b>Does it work with an iPhone and with Android?</b></summary>

The page for phones runs in the browser of the phone. The first time the browser warns, because no company gives out certificates for a computer at home. Compare the number that Kaeru shows.

</details>

<details>
<summary><b>Is sync a backup?</b></summary>

No. A mistake goes to the other computers too. Kaeru keeps replaced files for 30 days, but a backup keeps every date. Use both.

</details>

<details>
<summary><b>Can an AI agent delete my files with it?</b></summary>

No. There is no tool for it. An agent can look into the folders that you chose and ask for a copy, a move or a backup. Nothing starts before your yes.

</details>

<details>
<summary><b>Does Kaeru send anything about me?</b></summary>

No. It talks only to the computers and places that you name.

</details>

<details>
<summary><b>What is it not for?</b></summary>

It is no replacement for Explorer and no virus scanner. The document "What it does not do" names every limit.

</details>

<details>
<summary><b>Why does Windows warn me at the first start?</b></summary>

Windows does not know the maker yet. Compare the SHA-256 sum of the file with the one beside the download, then choose "More info" and "Run anyway".

</details>

<details>
<summary><b>The phone or the other computer does not reach this one</b></summary>

The firewall of Windows has to let Kaeru in. Kaeru says when it does not, and opens the right page of the settings. The change is yours. Or show the code on the other computer and type it on this one.

</details>

<details>
<summary><b>It may not write into Documents or Pictures</b></summary>

Then *Controlled folder access* of Windows is on. Allow `kaeru-service.exe` in Windows Security.

</details>

<details>
<summary><b>Where are its notes, and how does it leave?</b></summary>

In `%LOCALAPPDATA%\Kaeru`, or in the folder `data` beside the program if it is portable. The uninstaller takes its entries out of Windows and shows every hidden folder again. For the portable one, `Kaeru.exe --clean-up` does the same; then delete the folder.

</details>

## Build it

<details>
<summary><b>Rust 1.100 or newer, and Node 24 or newer</b></summary>

```sh
cd apps/desktop && npm ci && npm run check && npm test && npm run build && cd ../..
cargo build --release --workspace
```

Put `Kaeru.exe` and `kaeru-service.exe` from `target\release` into one folder, and `kaeru-cli.exe` as `kaeru.exe` into a folder `bin` inside it. With the GNU toolchain `WebView2Loader.dll` has to be beside `Kaeru.exe` too. From that folder `node packaging/windows/pack.mjs FOLDER OUT` makes the ZIP and the installer (it needs NSIS), and `node packaging/notices.mjs` writes the licences of every part.

On a Mac and on Linux: `cargo build --release -p service -p cli`. For programs that run on every Linux, build for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`, and put both into one file with `packaging/linux/pack.sh`.

`cargo test --workspace` checks it. The tests make their own files in the folder for temporary files. They kill the program at every single step of a copy and look whether everything still arrives. Sync and the page for phones are tried on `127.0.0.1` only, with random changes, sudden ends and attacks. On a Mac and on Linux test `platform`, `link`, `sync`, `portal` and `cli`; the rest is only there on Windows. To try moves between two real drives, set `KAERU_TEST_DRIVE` to a folder on another drive that tests may use.

</details>

[How it is built](docs/architecture.md) · [Why it is built like that](docs/decisions) · [Every measurement](docs/benchmarks.md) · [What it does not do](docs/limitations.md)

## Licence

[AGPL-3.0](LICENSE). The parts of others in it, with their licences: [licences.txt](packaging/licences.txt).
