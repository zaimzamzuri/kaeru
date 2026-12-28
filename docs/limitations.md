# What Kaeru does not do

- **Permissions are not copied.** A copy gets the permissions of the folder it is put into, as in Explorer. Contents, times, attributes and extra streams are copied.
- **Extra streams** over 64 MB, and those of folders, are left out, and so are all of them on drives that cannot hold any, such as exFAT. A move then keeps the original and says so.
- **Files that another program holds open** are tried again at the end and then named. Kaeru does not close programs and makes no snapshots of a drive.
- **Links and junctions are left out** and named, because following them could go in circles.
- **Files with holes and compressed files** become ordinary ones and can take more room.
- **A disk that lies about flushing** can lose more than the last seconds when the power fails. Kaeru finds damage in the last 64 MB before a point by itself. Turn on *Read every copy again* if you want to be certain of all of it.
- **The tests end programs suddenly. They do not cut the power.** Those are two different things.
- **Network drives** use the same steps, but were not part of the measurements and the crash tests.
- **"Paste with Kaeru" is under "Show more options"** on Windows 11. Being in the first menu needs a signed package.
- **The programs are not signed,** so Windows may ask before it starts them.
- Windows only, 64 bit.
