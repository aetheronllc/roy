**Only through a VPN or a proxy.** Choose it in Settings, *Network*. Every connection is tied to the VPN, and when it drops, downloads stop and go on once it is back. The proxy is SOCKS5; whatever it cannot carry is switched off.

**Warnings about programs.** A program that pretends to be a film, like `film.mkv.exe`, is pointed out and not selected. Everything downloaded is marked as coming from the internet, so Windows and macOS check it before it first runs.

**Downloads take turns**: choose how many run at the same time.

**Settings are in four tabs**, with new ones: start at login, keep the computer awake while downloading, back to the defaults. A new port works at once, without a restart.

### Which file

| System | File |
| --- | --- |
| Windows 10, 11 | `-setup.exe` installs for the current user, `-portable.exe` runs as is |
| macOS 11 and later | `.dmg`, Intel and Apple silicon |
| Linux | `.deb`, `.rpm` or `.AppImage`; `amd64`, `x86_64` for most computers, `arm64`, `aarch64` for ARM |

The builds are not signed with a paid certificate, so the system asks once. Windows: *More info*, then *Run anyway*. macOS: after the first launch is blocked, System Settings, *Privacy & Security*, *Open Anyway*.
