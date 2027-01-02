# Patched dependencies

Parts of [rqbit](https://github.com/ikatson/rqbit) 9.1.0, Apache-2.0. Every change is marked
with a `Roy:` comment. Drop a folder and its `[patch.crates-io]` line once the fix is upstream.

`librqbit`: the web interface, examples and tests are left out.

- The speed limits of a single torrent can be changed while it runs.
- Files can have another name on the disk than in the torrent.
- Proxy logins and passwords are sent as they are, not as they look inside a URL.

`librqbit-core`: what a torrent claims about itself is checked before anything uses it.

- A piece length of zero, sizes that overflow, and fewer hashes than pieces are refused. They used to crash the engine or reserve memory at will.
- File names are checked after decoding. Names that Windows reads as another drive, a device or
  a hidden stream of a file are refused there: `C:x.exe` used to escape the download folder.

`librqbit-dualstack-sockets`: sockets can be tied to a network interface on Windows too.

`librqbit-tracker-comms`: UDP trackers can be switched off, and HTTP trackers asked through a client
of Roy's, so that nothing goes around a VPN or a proxy. Also, when an IPv6 socket cannot be opened, `UdpTrackerClient::new` falls
back to IPv4. Without it the engine does not start on systems with IPv6 switched off.
