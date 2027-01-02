**Take over from qBittorrent and µTorrent.** The list, the folders and the files you already have. Nothing is downloaded again.

**Subscriptions.** Paste the address of an RSS feed, say which words the title should have, and new episodes download themselves.

**Control from a phone** in your home network: scan the code in Settings, *Network*.

**Move torrents** to another folder while they seed. Finished downloads can have a folder of their own.

**Options for each torrent**: speed limits, trackers, and a fresh check of the files.

**Only through a VPN or a proxy.** Every connection is tied to the VPN, and when it drops, downloads stop and go on once it is back.

**Warnings about programs.** A program that pretends to be a film, like `film.mkv.exe`, is pointed out, not selected, and kept under a name that does not open. Everything downloaded is marked as coming from the internet, so Windows and macOS check it before it first runs.

**Downloads take turns**, Roy can start at login and keep the computer awake, and your own files can be shared with a link.

### Which file

| System | File |
| --- | --- |
| Windows 10, 11 | `-setup.exe` installs for the current user, `-portable.exe` runs as is |
| macOS 11 and later | `.dmg`, Intel and Apple silicon |
| Linux | `.deb`, `.rpm` or `.AppImage`; `amd64`, `x86_64` for most computers, `arm64`, `aarch64` for ARM |

The builds are not signed with a paid certificate, so the system asks once. Windows: *More info*, then *Run anyway*. macOS: after the first launch is blocked, System Settings, *Privacy & Security*, *Open Anyway*.
