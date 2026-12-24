# Moving from Windows to ProtOS: design

Status: started 2026-12-24. Internal name `ultima-port`.

## What it does for the person

1. They start one program **in Windows**. It checks the PC, makes room and installs ProtOS next to Windows. No USB stick.
2. In ProtOS they find **their files** and **their programs** where they expect them. Windows is still there, unchanged.
3. They use it for as long as they like. Everything that did not work is listed openly.
4. When they are happy, they press **Move everything**. Files and programs are copied into ProtOS and compared byte by byte.
   Only then can they delete Windows, and ProtOS takes over its space.

## Rules

- Until step 4 nothing on the Windows partition is written. It is mounted read-only.
- The system of ProtOS is read-only and separate from the person's files and programs, as on every Atomic system. An update
  or a broken program cannot damage the files, and the system can go back without touching them.
- Windows is never deleted by itself, never as part of another step, and never while anything on the list is open:
  a file that was not copied and compared, a file that is only online, a file Windows has encrypted, or an unread disk.
- What cannot work is said before the person starts, not after.

## Steps of the work

| Step | What | Where |
|---|---|---|
| P1 | **Scan.** Reads the Windows registry and disk: programs, how each is opened, whose files are where, what is only online | `ultima-port` |
| P2 | **Try.** Shortcuts to the files; programs run from the Windows partition in the box every Windows program gets | `ultima-port`, `ultima-winbox` |
| P3 | **Window** for P1 and P2 in ProtOS: "From Windows" | app |
| P4 | **Move.** Copy, compare, continue after an interruption, then point the shortcuts and boxes at the copies | `ultima-port` |
| P5 | **Delete Windows.** Remove its partitions and start entry, give the room to ProtOS (`btrfs device add`, so nothing is moved) | helper with administrator rights |
| P6 | **Setup in Windows** (`ProtOS Setup.exe`): checks, shrinks C: with Windows' own tool, puts the installer on the disk, starts it once | Windows program |

P5 and P6 change partitions, so they get their own tests with real Windows disks in virtual PCs before anybody else runs them.

## P1: where the facts come from

| Fact | Source |
|---|---|
| Installed programs | `SOFTWARE` and every person's `NTUSER.DAT`: `Microsoft\Windows\CurrentVersion\Uninstall`, also `WOW6432Node` |
| How a program is opened | Shortcuts (`.lnk`) in the Start menu and on the desktop |
| Apps of the Microsoft Store | `SOFTWARE`: `Appx\AppxAllUserStore\Applications` |
| Whose files, and where | `SOFTWARE`: `ProfileList`; `NTUSER.DAT`: `User Shell Folders` (also when Documents is on D: or in OneDrive) |
| Programs with their own drivers | `SYSTEM`: services of type 1 and 2 whose file belongs to the program |
| Only online, encrypted by Windows | file attributes, `system.ntfs_attrib` on Linux |

Each program gets one answer:

- **There is a version for ProtOS** (same program from the Store, often better).
- **Can be tried.** The scan cannot know if it will work. Only starting it can.
- **Not needed** (drivers, Visual C++ and .NET parts, updaters).
- **Will not work**, with the reason (own drivers, virus scanners, Microsoft Store apps, games with anti-cheat drivers).

## P2: a program from the Windows partition

Bottles stays available as a tool. The programs themselves run in `ultima-winbox`, as those from the Store do: it uses the
same engine (Wine), and each program is closed off from the files and from the other programs.

- Its folder in `Program Files` is mounted read-only into the box, at the same place. An ordinary user cannot write there in
  Windows either. Programs in a personal folder are copied, because they write into their own folder.
- Its part of the registry is taken along: keys named after the maker or the program, and keys that mention its folder.
- Its settings (`AppData`, `ProgramData`) are copied, so the first start already knows the person.
- The person's folder has the same name inside the box (`C:\Users\Anna`), so paths in settings keep working.

## Known limits

- Activation: many paid programs notice the new system and ask for the licence again.
- Passwords that Windows has locked to the person (saved in Chrome or Edge, for example) cannot be taken along.
- With BitLocker the partition has to be unlocked with the recovery key.
- A Windows that was only paused (fast startup) has to be shut down fully first.
