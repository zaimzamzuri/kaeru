# How fast it is

Measured on 29 December 2026 with `kaeru bench` on one computer (Windows 11, build 26200). One file of random bytes. The middle of three rounds, and each round begins with another program. The clock stops when everything is **on the disk**, for all of them: Windows and robocopy say that they are done earlier than that, and are given the time to finish. Before each copy Windows was made to forget the file.

| From → to | Size | Kaeru | Kaeru, reads the copy again | Windows (`CopyFileEx`) | `robocopy /J` |
| --- | ---: | ---: | ---: | ---: | ---: |
| NVMe SSD → itself | 2 GB | 565 MB/s | 484 MB/s | 578 MB/s | 484 MB/s |
| NVMe SSD → two SATA SSDs | 1 GB | 924 MB/s | 473 MB/s | 689 MB/s | 735 MB/s |
| Hard disk → itself | 768 MB | 51.8 MB/s | 33.5 MB/s | 53.2 MB/s | 35.5 MB/s |
| Hard disk → USB hard disk | 768 MB | 36.9 MB/s | 18.8 MB/s | 36.9 MB/s | 37.4 MB/s |

The drives were in use and partly full, so take these as what they are: one computer on one day. What they show is that the points, which make a copy able to go on, cost next to nothing there. Your disks will give other numbers: `kaeru bench FROM TO --size 4`.

## The same folder on several computers

Measured on 29 December 2026 with two Kaeru services on the same computer, which spoke to each other over 127.0.0.1, both folders on one SATA SSD. **No network is in these numbers.** Between two computers, the network is usually the slowest part: a cable of 1 Gbit/s carries at most about 110 MB/s.

| What | Size | Said before Start | Took | Speed |
| --- | ---: | ---: | ---: | ---: |
| 62 files, most of it in large ones | 1.68 GB | 4 s | 6.8 s | 249 MB/s |
| 6,002 files, large and small | 1.06 GB | 14 s | 12.8 s | 82 MB/s |
| 9,002 small files | 0.33 GB | 16 s | 17.6 s | 19 MB/s |

Afterwards both folders had the same names, sizes and times. The time before Start comes from trying the line out for a moment, so it is a guess, and it is corrected while the files go over. One changed file is on the other side after about 3 seconds; almost all of that is waiting until the program that writes it is quiet.
