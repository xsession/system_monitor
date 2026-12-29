# Disks

*Learn it step by step: [tutorial](tutorial/disks.md). How it works: [theory](theory/disks.md).*

The Disks page answers three questions: what takes the space, what makes it grow, and can the drive still be read everywhere. It changes nothing by itself; files are deleted only when you [ask for it](#delete-and-open-files).

## What takes the space

[![The Disks page with the map of a home folder](assets/tutorial/disks.png)](assets/tutorial/disks.png)

Press **Scan** beside a drive, or enter any folder. The result is shown as a map and as a list:

- Each box on the **map** is a folder or file, as large as its share of the space. Click a folder to go into it, and use the path above the map to go back.
- The **list** shows the folders and files in the open folder, the largest first. The biggest files anywhere below it follow underneath.
- **Colour** switches the map between the kind of file and growth. Growth is known for folders, so files take the colour of the folder they are in.

A scan covers one drive. Drives mounted inside it are left out and named below the list. Links are not followed. Files under 1 MiB are added up rather than listed.

A scan usually takes seconds to minutes. An NTFS drive on Linux may need hours if it holds millions of files, because the `ntfs-3g` driver answers one request at a time. Other programs that use the drive get slower meanwhile. Scan only the folder you are interested in, and leave **daily** off for the whole drive.

Folders of other users and of the system can only be read with administrator rights. The page says how many were left out.

!!! note
    On Windows, compressed files count with their full length, and a file with several names counts once per name, which makes `C:\Windows\WinSxS` look larger than it is.

## Delete and open files

Right-click a file or folder on the map or in a list:

| Entry | What it does |
| --- | --- |
| **Open** | Goes into the folder |
| **Open with its program** | Opens the file. Programs and scripts are not started from here |
| **Show in the file manager** | Opens its folder with the file selected |
| **Measure again** | Scans only this folder and corrects the sizes around it |
| **Properties** | Size now, dates, owner, rights, and whether it is protected |
| **Copy path**, **Copy name** | Puts it on the clipboard |
| **Move to the trash** | You can bring it back. The room gets free when you empty the trash |
| **Delete for good** | Gone at once. For files in the trash this is the only way |

Before anything is deleted, you see the full path, the current size and the date, and have to agree. The list and the map are corrected without a new scan.

Not deleted from here are folders of the system, your home folder and those of others, folders with a drive mounted in them, and System Monitor itself. A file that has changed since you were asked stays too. Links are removed without what they lead to. Opening windows works only in a browser on the monitored PC.

To switch deleting off, set `delete_files = false` in the [settings](settings.md). The assistant cannot delete files.

## What grows

Growth is the difference between two scans, so it shows from the second scan on. Tick **daily** beside a drive to have it scanned once a day in the background while the monitor runs. On Linux, this scan waits whenever something else needs the drive or the processor.

The **Growth** panel lists where the change happened. The places do not overlap: if a folder is listed along with one inside it, its figure leaves out the inner one. At first, the comparison is with the scan closest to a week before. Choose another one under **since**.

The table of drives shows how fast each drive fills up and when it will be full. This comes from the [history](graphs.md#history) of free space, needs no scan, and appears after a day. The date appears after a week.

For each scan, the monitor keeps the size of the 5000 largest folders: every scan of the last two days, then one a day for a month, then one a week for two years. A folder that was too small to be kept before is marked **new**. These files hold folder names and are in `disk-usage` in the [data folder](settings.md#data-folder). With `history_days = 0`, nothing is kept.

## Bad sectors

A bad sector is a place on the drive that can no longer be read. The check reads the drive from the first to the last byte and marks:

| Colour | Meaning |
| --- | --- |
| Green | Read without trouble |
| Yellow | One block of 1 MiB took more than half a second. The drive may have tried several times, or another program kept it busy |
| Red | Cannot be read. Back up now and replace the drive |

**Quick check** reads samples from all over the drive and takes a minute or so. It finds larger damage and slow areas, but easily misses single sectors. **Check whole drive** finds them all. An SSD takes up to an hour per terabyte, a hard disk two to three hours.

The check only reads, so your data is safe and you can keep working. Below the map, a chart shows the reading speed along the drive. Hard disks get slower towards the end, which is normal.

Reading a whole drive needs administrator rights:

| System | How |
| --- | --- |
| Linux | The system asks for your password in its own window. The dashboard never sees it. If no window appears, or you use the dashboard from another device, run `sudo system-monitor surface /dev/sda` |
| Windows | Start System Monitor as administrator |
| macOS | `sudo system-monitor surface /dev/rdisk0` |

The last result of each drive is kept. If it found unreadable places, the [Health](health.md) page warns too.

What a drive counts itself, such as sectors it has replaced, is on the Health page. The two add to each other: the drive's counters show damage it has met, and the check finds damage in places that nobody has read for years.

## File systems with errors

**File systems** (Linux) lists every partition and says whether its file system has errors on record, or was not closed properly. The record of a mounted ext4 or btrfs is open to everyone. For all others press **Read all (password)**. Nothing is written. What was found also shows on the [Health](health.md) page, with the command that repairs it.

This is what the file system noted down while it was in use. It is no full check: **Check…** under Partitions does that.

## Change partitions

**Partitions**, at the top of the page (Linux), creates, deletes, moves, resizes, splits, copies, formats, checks, labels and erases partitions, makes and converts partition tables, clones a drive and finds lost partitions. Click a partition for its buttons, or click it with the right button for all entries. Click beside the partitions for what concerns the whole drive.

Nothing happens at first. Each change goes to the list **Planned, not done yet**, and the picture shows the drive as it will be. **Carry out** shows all steps, wants you to type the name of the drive, and then the system asks for your password.

!!! warning
    Back up what matters first. A power cut or a failing drive while a partition is moved loses data. **Stop** therefore waits for the end of the current step.

- What the running system uses cannot be changed, except that ext4 can grow at its end. Start the PC from a USB stick for everything else.
- Each partition shows how much of it is free. For one that is not mounted, **Read free space** asks for the password; nothing is changed by it. Where a file system does not tell, it says unknown.
- The partition table is saved before every change, in `partition-tables` in the data folder. **Put a saved table back…** brings deleted partitions back as long as nothing was written since. It does not undo moving or formatting.
- After each step the drive is read again. If it is not as planned, no further step is done.
- ext2, ext3, ext4, NTFS and swap can be resized. FAT, exFAT, btrfs, XFS and others can be moved and copied, but not resized.
- An NTFS partition that was resized is checked by Windows at its next start. That is normal.
- NTFS cannot be converted to FAT32 or back, two partitions with files cannot be merged, and dynamic disks of Windows cannot be changed.
- For a file system that is not offered, install its programs: exfatprogs, btrfs-progs, xfsprogs or f2fs-tools.

**Open an image…** and **New image…** do the same with a file that holds the contents of a drive. That needs no password, and is a safe way to try things out.

## Make a boot stick

**Boot stick** (Linux) puts an image on a USB stick or memory card, so that a PC installs or starts a system from it. Only sticks and cards are offered, never a drive inside of the PC or a USB hard disk.

1. Plug the stick in, choose it, and choose the image: .iso, .img, .raw or .wic, also packed with xz, gzip, bzip2 or zstd.
2. Paste the SHA-256 checksum from the download page, if there is one. A damaged download is then noticed before anything is written.
3. Press **Make the stick…**. Everything on the stick is lost.

Most images of Linux are written byte by byte. They start with UEFI and an old BIOS, as their makers built them. The image of a Windows disc cannot be written like that, so its files are copied onto FAT32, which UEFI can read. If a file is too large for FAT32, as in newer versions of Windows, a second partition with NTFS holds all files. Such a stick needs UEFI; an old BIOS does not start it.

- **Read back and compare** finds sticks that are broken.
- **Test all of the stick first** fills it and reads it back. It finds sticks that hold less than they say.
- For Windows, the setup can be told to install without TPM, Secure Boot and 4 GB of memory, to allow a local account, and to answer no to sending data. Microsoft does not support Windows 11 on such PCs, and newer versions may ignore these answers.

## Repair how the PC starts

**Start-up** (Linux) shows the systems on the PC, the entries of the UEFI firmware, and what is wrong with them. That is for PCs with Linux and Windows side by side above all. **Look into all partitions** asks for the password, and is needed to see most of it. Nothing is changed by looking.

It finds a firmware without entries or order, entries that lead nowhere, a GRUB whose partition is gone, systems that are missing in GRUB's menu, a menu that is hidden, an EFI partition that is not mounted, lines in `/etc/fstab` that hold up the start, lost loaders of Windows, a Windows that only sleeps, and clocks that differ.

**GRUB's menu** lists the entries as they are shown at the start. Move them with the arrows, choose which one starts by itself, and press **Set this order…**. The order is kept when a new kernel is installed. An entry that is new, such as a system that was just found, comes last. **Usual order…** goes back. The entries come from scripts in `/etc/grub.d`; those are switched off and run by `/etc/grub.d/06_system-monitor` instead, in the chosen order. If the new menu is not as asked for, the old one is put back.

Tick what should be repaired and press **Repair…**. All steps are shown first. Then the old files and a list of the old entries go to `/var/backups/system-monitor`. The list of entries is for reading: `efibootmgr` enters them again.

!!! warning
    A repair can fail, and a PC can refuse to start afterwards. Make a boot stick with a Linux before you begin.

- If no system starts any more, start a Linux from a stick, run System Monitor there, and use the repairs for the system on the drive. GRUB is installed for Debian, Ubuntu and what is made from them. Others need their own way.
- The start list of Windows (BCD) cannot be made from Linux. The page then tells what to enter on a Windows stick.
- Encrypted systems and volumes of LVM are not looked into.

## From the command line

```sh
system-monitor space /home
system-monitor surface
system-monitor surface /dev/sda --quick
sudo system-monitor startup
```

`space` scans and also shows what changed since an earlier scan. `surface` without a drive lists the drives. It ends with 0 only if everything could be read, so scripts can use it.
