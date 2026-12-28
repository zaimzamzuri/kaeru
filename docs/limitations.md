# What Kaeru does not do

- **Permissions are not copied.** A copy gets the permissions of the folder it is put into, as in Explorer. Contents, times, attributes and extra streams are copied.
- **Extra streams** over 64 MB, and those of folders, are left out, and so are all of them on drives that cannot hold any, such as exFAT. A move then keeps the original and says so.
- **A check is not written down.** If the service ends in the middle of one, it has to be started again. The results are gone when Kaeru is quit.
- **MD5, SHA-1 and SHA-512 are not compared,** only SHA-256 and BLAKE3.
- **"By size and time" can miss a damaged file.** Only *Compare every byte* reads what is in them.
- **Files that another program holds open** are tried again at the end and then named. Kaeru makes no snapshots of a drive.
- **Not every program that uses something can be found.** Programs of an administrator, services and parts of Windows show with their files, but not with a folder they only stand in. Drivers never show.
- **Kaeru ends no part of Windows, no service and no program of an administrator,** and never closes a single file inside another program.
- **Removing a drive** was tried up to the moment at which Windows is asked, and not with a real drive.
- **Links and junctions are left out** and named, because following them could go in circles.
- **Files with holes and compressed files** become ordinary ones and can take more room.
- **A disk that lies about flushing** can lose more than the last seconds when the power fails. Kaeru finds damage in the last 64 MB before a point by itself. Turn on *Read every copy again* if you want to be certain of all of it.
- **The tests end programs suddenly. They do not cut the power.** Those are two different things.
- **Network drives** use the same steps, but were not part of the measurements and the crash tests.
- **The entries in Explorer are under "Show more options"** on Windows 11. Being in the first menu needs a signed package.
- **The programs are not signed,** so Windows may ask before it starts them.
- Windows only, 64 bit.
