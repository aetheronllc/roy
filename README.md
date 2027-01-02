<div align="center">
<img src="assets/icon.svg" width="112" alt="">

# Roy

A light, free torrent client for Windows, macOS and Linux.

[Download](https://github.com/aetheronllc/roy/releases/latest) | [Русский](README.ru.md)
</div>

![Roy downloading three torrents, with the traffic of each one drawn in its own colour](docs/dark.png)

*Roy* (рой) is Russian for *swarm*, which is what BitTorrent calls the people sharing a file.

## What is different

**Every torrent has its own colour.** The river at the top shows which one is using your
connection, the ribbon in each row shows the pieces that have really arrived, and both light up
as new ones land.

**It stays small.** A few megabytes to download: written in Rust, and it uses the web view your
system already has instead of bringing a browser along. When the window is hidden it stops
drawing altogether.

**It stays out of the way.** No ads, no accounts, no telemetry. Twice a day it asks GitHub whether
there is a new version, and you can turn that off.

## What it does

- Magnet links, `.torrent` files, web links. Drop them on the window or paste anywhere in it
- Pick files before the download starts, or change your mind later
- Watch video while it downloads, in the player you already use
- Share your own files: drop a folder, get a link. Roy only reads them, never changes or deletes
- Slow mode: one click to leave the connection to others, or by the clock, with limits you choose
- Goes online only through your VPN or a SOCKS5 proxy, if you say so, and stops when it is gone
- Takes over from qBittorrent and µTorrent: the list, the folders, and the files you already have
- Subscriptions: new episodes from an RSS feed download themselves, one version of each
- Control from a phone in your home network, with a QR code
- Moves torrents to another folder, and finished ones to a folder of their own
- Limits and trackers for each torrent, and a fresh check of its files
- Downloads take turns when there are many. Can start with the computer and keep it awake
- Shows free space before a download, and says when it will not fit
- DHT, UDP and HTTP trackers, µTP, UPnP, local peers
- Keeps going in the tray, tells you when a download is done, can stop seeding at a ratio
- Light and dark themes. English, Russian, Uzbek

![The side panel with a map of pieces and a list of files, light theme](docs/light.png)

## Install

| System | File |
| --- | --- |
| Windows 10 and 11 | `-setup.exe`, or `-portable.exe` to run without installing |
| macOS 11 and later | `.dmg`, for Intel and Apple silicon |
| Linux | `.deb`, `.rpm` or `.AppImage`, x86-64 and ARM64 |

The builds are not signed with a paid certificate, so the system asks once:

- **Windows**: in the SmartScreen window choose *More info*, then *Run anyway*.
- **macOS**: after the first launch is blocked, open System Settings, *Privacy & Security*, and
  choose *Open Anyway*.

## Only through a VPN or a proxy

Settings, *Network*. The rule is "this way or not at all":

- **VPN**: every connection is tied to the VPN's network interface. When it disappears, Roy stops
  and says so, and goes on when it is back. Names of trackers are looked up by the system, so
  that part is as private as the DNS settings of your VPN.
- **Proxy** (SOCKS5): everything goes through it, looking up names included. What a proxy cannot
  carry is switched off: DHT, UDP trackers, µTP and incoming connections. Torrents that have only
  UDP trackers will not find anyone this way.

The proxy password is kept in `settings.json`, which on macOS and Linux only you can read.

## From a phone

Settings, *Network*, *Control from a phone*. Point the camera at the code, and the list opens in the
browser of the phone. It can start, stop and add torrents, and nothing else: no files, no folders,
no settings.

It is off until you turn it on, and answers only in your home network. The code holds a key that
signs every request, so others in the network can neither give orders nor repeat yours. They could
read the names of your torrents, because browsers allow no encryption with a computer that has no
domain name. So leave it off in networks you share with strangers.

## Keys

| | |
| --- | --- |
| Ctrl+V | Add the link from the clipboard |
| Ctrl+N, Ctrl+O | Add a link, open a file |
| Ctrl+F | Find in the list |
| Ctrl+A, Ctrl+click, Shift+click | Select several |
| Space | Pause or resume |
| Delete | Remove |
| Double click | Open the folder |

On a Mac use ⌘ instead of Ctrl.

## Build it yourself

You need Rust 1.95+, Node 22+ and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
npm install
npm run tauri dev      # run
npm run tauri build    # make packages
npm run dev            # only the interface, in a browser, with a pretend engine
cd src-tauri && cargo test
```

The tests start a seeder and a tracker on localhost and download from them for real.
`tests/hostile.rs` opens torrents made to do harm, `tests/privacy.rs` checks that nothing goes
around the VPN or the proxy, and `npm run e2e` drives the built app
(Linux, needs `tauri-driver`, see the top of `e2e/roy.test.mjs`). `cargo run --example local_swarm` gives you the same swarm to play with.

| Where | What |
| --- | --- |
| `src-tauri/src/engine.rs` | Everything about torrents, without a word about windows |
| `src-tauri/src/net.rs` | The way online: directly, through a VPN, through a proxy |
| `src-tauri/src/moving.rs` | Another folder, other trackers, checking files again |
| `src-tauri/src/import.rs`, `feeds.rs` | Other clients' lists, subscriptions |
| `src-tauri/src/remote.rs`, `phone/` | The page for phones |
| `src-tauri/src/safety.rs` | What in a torrent is safe to open and what deserves a warning |
| `src-tauri/src/stream.rs` | Local server that feeds a file to a player while it downloads |
| `src-tauri/src/app.rs` | Window, tray, notifications, commands for the interface |
| `src/` | The interface: Svelte and canvas |

## Security

Torrents and links come from strangers, so Roy treats them that way: names cannot lead out of the
download folder, sizes are checked before memory is reserved, programs from a torrent are never
started on a click, a program that pretends to be a film is pointed out, not selected, and
if a piece brings it along, kept under a name that does not open, and
everything downloaded is marked as coming from the internet, so that Windows and macOS check it
before it first runs. The window cannot load or contact anything outside the app. The server
that feeds your player listens on 127.0.0.1 only, behind a random address.

A feed cannot send Roy to machines in your own network.

Found a hole? Open an issue that says so, without the details, and we will agree on a private way
to pass them on.

## Code signing and privacy

Who builds and signs the releases: [docs/code-signing.md](docs/code-signing.md). What Roy sends and
where: [docs/privacy.md](docs/privacy.md).

## Thanks

The BitTorrent engine is [librqbit](https://github.com/ikatson/rqbit) by Igor Katson. The window
is [Tauri](https://tauri.app). The typefaces are Golos Text and Sofia Sans, under the SIL Open
Font License.

Roy does not search for or host anything. What you download and share with it is up to you and
the laws where you live.

[MIT](LICENSE)
