# How fast it is

Measured on 29 December 2026 with `kaeru bench` on one computer (Windows 11, build 26200). One file of random bytes. The middle of three rounds, and each round begins with another program. The clock stops when everything is **on the disk**, for all of them: Windows and robocopy say that they are done earlier than that, and are given the time to finish. Before each copy Windows was made to forget the file.

| From → to | Size | Kaeru | Kaeru, reads the copy again | Windows (`CopyFileEx`) | `robocopy /J` |
| --- | ---: | ---: | ---: | ---: | ---: |
| NVMe SSD → itself | 2 GB | 565 MB/s | 484 MB/s | 578 MB/s | 484 MB/s |
| NVMe SSD → two SATA SSDs | 1 GB | 924 MB/s | 473 MB/s | 689 MB/s | 735 MB/s |
| Hard disk → itself | 768 MB | 51.8 MB/s | 33.5 MB/s | 53.2 MB/s | 35.5 MB/s |
| Hard disk → USB hard disk | 768 MB | 36.9 MB/s | 18.8 MB/s | 36.9 MB/s | 37.4 MB/s |

The drives were in use and partly full, so take these as what they are: one computer on one day. What they show is that the points, which make a copy able to go on, cost next to nothing there. Your disks will give other numbers: `kaeru bench FROM TO --size 4`.

## The page for phones

Measured on 30 December 2026 on one computer over `127.0.0.1`, with a file of 1 GB of random bytes on a SATA SSD. **No network is in these numbers**, and the other side was a small program and not a phone. A good wireless network carries 50 to 100 MB/s, so it is the slowest part.

| What | Speed |
| --- | ---: |
| Fetch from the computer | 507 MB/s |
| Bring to the computer, every piece checked and made safe on the disk | 190 MB/s |

Both files were the same as the original afterwards. The service never used more than 31 MB of memory.

## The same folder on several computers

**Between two computers.** Measured on 29 December 2026 in a home network: a Windows computer on a cable and a Mac mini (M1) on the wireless network. For comparison, 262 MB sent through `ssh` at the same place ran at 65 and 73 MB/s.

| What | Size | Said before Start | Took | Speed |
| --- | ---: | ---: | ---: | ---: |
| Windows → Mac: 1,507 files, one of them 315 MB | 371 MB | 10 s | 5.4 s | 69 MB/s |
| Mac → Windows: 803 files, one of them 210 MB, made while both were connected | 214 MB | | 7.3 s, 3 of them waiting until the files are quiet | |

Afterwards all files had the same names, sizes, times and SHA-256 sums on both. A large file that only got another name took no traffic. When Kaeru was ended in the middle of a file of 252 MB, on either side, only the rest went over the network after the new start.

**Sent once,** between the same two computers. Measured on 30 December 2026, from the command to the last file in its place, so counting, asking and the list are in these times.

| What | Size | Took | Speed |
| --- | ---: | ---: | ---: |
| Windows → Mac: 1,507 files, one of them 315 MB | 371 MB | 6.4 s | 58 MB/s |
| Mac → Windows: 802 files, one of them 210 MB | 214 MB | 7.2 s | 30 MB/s |

Afterwards names, sizes, times and SHA-256 sums were the same. When Kaeru on the Mac was killed in the middle of a file of 315 MB, no half file was to be seen, and it went on from the last safe point.

**Windows and Linux.** Measured on 30 December 2026 between Windows and a Debian in WSL 2 on the same computer, so **no real network is in these numbers**.

| What | Size | Took | Speed |
| --- | ---: | ---: | ---: |
| Kept the same: 1,507 files, one of them 315 MB | 371 MB | 5.2 s | 72 MB/s |
| Sent once: the same files | 371 MB | 4.1 s | 90 MB/s |
| One file | 252 MB | 1.8 s | 144 MB/s |

Then 4 bytes in the middle of that last file were changed: 0.26 MB went over. 100 KB more at its end: 0.10 MB went over. Afterwards everything had the same SHA-256 sums.

**On one computer.** Measured on 29 December 2026 with two Kaeru services on the same computer, which spoke to each other over 127.0.0.1, both folders on one SATA SSD. **No network is in these numbers.** Between two computers, the network is usually the slowest part: a cable of 1 Gbit/s carries at most about 110 MB/s.

| What | Size | Said before Start | Took | Speed |
| --- | ---: | ---: | ---: | ---: |
| 62 files, most of it in large ones | 1.68 GB | 4 s | 6.8 s | 249 MB/s |
| 6,002 files, large and small | 1.06 GB | 14 s | 12.8 s | 82 MB/s |
| 9,002 small files | 0.33 GB | 16 s | 17.6 s | 19 MB/s |

Afterwards both folders had the same names, sizes and times. The time before Start comes from trying the line out for a moment, so it is a guess, and it is corrected while the files go over. One changed file is on the other side after about 3 seconds; almost all of that is waiting until the program that writes it is quiet.
