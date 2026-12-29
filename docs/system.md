# System

The **System** page shows the log, the services and the settings of the operating system, and changes them. It works on Linux with systemd and on Windows, only in a browser on the PC itself.

## Log

Choose the log at the top left: the messages of the kernel (what `dmesg` shows), those of the whole system, or those of your own programs. On Windows these are the event logs. Narrow it down by level, by start of the PC, by service, or by a word. **Follow** adds new lines as they come, and **Save…** writes what is shown to a file.

## Services

The list has all services of the system, or your own ones. Click one to see its state, its last result and its settings file. From there you start, stop and restart it, or choose whether it starts by itself. **Show its log** opens the log with only this service.

**Add settings…** (Linux) writes lines into a file beside the original, so an update of the service does not remove them.

## Settings

| Store | What is in it |
| --- | --- |
| Kernel (Linux) | The values that `sysctl` knows. A change counts at once, and is kept for the next start |
| Desktop (Linux) | The settings of GNOME and of programs that use dconf |
| Files (Linux) | Text files in `/etc`. The files with accounts and passwords are not opened for changes |
| Registry (Windows) | Keys and values, as in regedit, with import of .reg files |

## Changes

Before anything is changed, the page shows what will be done and what can go wrong. If a change needs an administrator, the system asks for the password. System Monitor never sees or keeps it.

Every change is listed under **Changes**, with a button to undo it. Files are copied to `/var/backups/system-monitor` before they are changed, and files for sudo, SSH and the mounts at start are checked first: a file with a mistake is not put in place.

!!! warning
    A wrong setting can keep the PC from starting or cut off a connection from another PC. Change one thing at a time.
