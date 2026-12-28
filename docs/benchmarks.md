# How fast it is

Measured on 29 December 2026 with `kaeru bench` on one computer (Windows 11, build 26200). One file of random bytes. The middle of three rounds, and each round begins with another program. The clock stops when everything is **on the disk**, for all of them: Windows and robocopy say that they are done earlier than that, and are given the time to finish. Before each copy Windows was made to forget the file.

| From → to | Size | Kaeru | Kaeru, reads the copy again | Windows (`CopyFileEx`) | `robocopy /J` |
| --- | ---: | ---: | ---: | ---: | ---: |
| NVMe SSD → itself | 2 GB | 565 MB/s | 484 MB/s | 578 MB/s | 484 MB/s |
| NVMe SSD → two SATA SSDs | 1 GB | 924 MB/s | 473 MB/s | 689 MB/s | 735 MB/s |
| Hard disk → itself | 768 MB | 51.8 MB/s | 33.5 MB/s | 53.2 MB/s | 35.5 MB/s |
| Hard disk → USB hard disk | 768 MB | 36.9 MB/s | 18.8 MB/s | 36.9 MB/s | 37.4 MB/s |

The drives were in use and partly full, so take these as what they are: one computer on one day. What they show is that the points, which make a copy able to go on, cost next to nothing there. Your disks will give other numbers: `kaeru bench FROM TO --size 4`.
