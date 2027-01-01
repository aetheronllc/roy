# Patched dependencies

Parts of [rqbit](https://github.com/ikatson/rqbit) 9.1.0, Apache-2.0. Every change is marked
with a `Roy:` comment. Drop a folder and its `[patch.crates-io]` line once the fix is upstream.

`librqbit-core`: what a torrent claims about itself is checked before anything uses it.

- A piece length of zero, sizes that overflow, and a number of hashes that does not match the
  number of pieces are refused. They used to crash the engine or reserve memory at will.
- File names are checked after decoding. Names that Windows reads as another drive, a device or
  a hidden stream of a file are refused there: `C:x.exe` used to escape the download folder.

`librqbit-tracker-comms`: when an IPv6 socket cannot be opened, `UdpTrackerClient::new` falls
back to IPv4. Without it the engine does not start on systems with IPv6 switched off.
