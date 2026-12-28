# Disks

Three questions, three methods: adding up folders, comparing two sums, and reading the drive itself. None of them changes anything on it.

**Try it:** [Clean up a disk](../tutorial/disks.md) · **Look it up:** [Disks](../disks.md)

## Adding up

No system keeps the size of a folder. To know it, every file in it has to be looked at.

![Several threads read folders. Each folder first adds up its own files. Then the sizes are added from the innermost folders outwards.](../assets/theory/disk-scan.svg)

Two to eight threads share a list of folders to read, and add the folders they find to it. So a large folder does not hold up the others. On a drive that is served by a program instead of the kernel, such as NTFS with `ntfs-3g`, only two threads work, because it answers one request at a time anyway.

The total should match what the system calls *used*. That takes some care:

- **Links are not followed.** Otherwise the same files would count again elsewhere, or a link to a folder above would never end.
- **Other drives are left out**, even if they appear as a folder.
- **A file with several names counts once.** On Linux and macOS, the first path in the alphabet gets it, so it does not wander from scan to scan.
- **Files count with the room they take**, not with their length. A 100 GB disk image that is mostly empty may take 5 GB.

If the scan finds much less than is in use, the page says so. The rest is in folders it may not read, or in deleted files that a program still holds open.

## The map

A bar chart of ten thousand folders would be useless. The map gives every folder an **area** that matches its size, and draws what is inside within that area. Large things catch the eye, however deep they lie. The boxes are kept as square as possible, because long thin strips are hard to compare.

## What grew?

After each scan, the sizes of the 5000 largest folders are saved. Growth is the difference between two of these lists.

Simply listing every folder that grew would be misleading. If a file in `home/projects/models` grew by 60 GB, then `models`, `projects` and `home` all grew by 60 GB:

![Two scans are compared folder by folder. A folder that grew because of one folder inside it is not listed twice.](../assets/theory/disk-growth.svg)

So the list is made from the inside outwards. A folder is only named for the part of its change that no folder inside it explains.

A folder can also be new, or have been too small to be saved last time. Its earlier size is unknown then, and the page marks it as **new**.

## How long scans are kept

![All scans of the last two days are kept, then one a day for a month, then one a week for two years.](../assets/theory/disk-kept.svg)

As with the [history](history.md), what is recent is kept finely and what is old coarsely. One scan takes well under a megabyte.

**When will it be full?** For this no scan is needed. The free space is in the history anyway. The average growth of up to 30 days gives the pace, and the free space divided by it gives the days that are left. The date only appears after a week, because a single large download would otherwise predict a full drive by Friday.

## Bad sectors

A drive notices a bad sector only when it is read. If nobody has opened a photo for five years, nobody knows whether it can still be opened. So the check reads **everything**, in blocks of 1 MiB, past the system's cache. Reading through the cache might test the RAM instead of the drive.

When a block cannot be read, the check closes in:

![A block of one mebibyte cannot be read. It is halved again and again. The readable halves turn green, until a single piece of four kibibytes is left.](../assets/theory/bad-sector.svg)

So one bad sector is not reported as a megabyte of lost data, and the page can say which partition it is in.

A failing drive often tries for seconds before it gives up on a sector. Three rules keep that from lasting forever:

- After a minute with one block, what is left of it counts as unreadable without closing in further.
- After 64 bad blocks in a row, the check ends, because then the whole drive has probably failed.
- If the drive no longer answers at all, that is reported as such, not as bad sectors.

**Slow** blocks took more than half a second. A healthy drive needs a few milliseconds. The drive may have needed several tries, or another program kept it busy at that moment, so a few of them prove nothing.

**The speed along the drive** normally falls on a hard disk. The outer tracks are longer and come first, so more data passes the head per turn. On an SSD the line is flat.

## Rights

Reading a drive past its files means reading everybody's files. The system allows that only with administrator rights. On Linux the dashboard stays without them: a small helper with the rights reads the drive, and reports only what could be read and how fast, never the content. It ends together with the dashboard.

## Limits

- A quick check takes 8192 samples. It finds a damaged area, but hardly ever a single sector.
- The check cannot see sectors that the drive has replaced already. The drive counts these itself, on the [Health page](../health.md).
- Growth can only be seen between two scans. What came and went in between leaves no trace.
