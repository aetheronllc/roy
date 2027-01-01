# Patched dependencies

`librqbit-tracker-comms` 9.1.0 (Apache-2.0, part of [rqbit](https://github.com/ikatson/rqbit)).
The only change is in `UdpTrackerClient::new`: when an IPv6 socket cannot be opened, it
falls back to IPv4. Without it the engine does not start on systems with IPv6 switched off.
Drop this folder and the `[patch.crates-io]` entry once the fix is upstream.
