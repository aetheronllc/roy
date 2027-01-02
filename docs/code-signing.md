# Code signing policy

Releases of Roy are not signed yet. This is how they are made, and how they will be signed.

- Every file of a release is built by GitHub Actions from a commit in this repository, with
  [release.yml](../.github/workflows/release.yml). Nobody uploads files by hand.
- Only Roy's own program and installer are signed, not the work of others.
- Each release is approved by hand before it is signed.

| Role | Who |
| --- | --- |
| Author, reviewer, approver | [aetheronllc](https://github.com/aetheronllc), AETHERON LLC, Tashkent |

# Privacy

Roy has no accounts, no telemetry and no server of its own. It sends nothing to its authors.

What it does send, because that is how it works or because you asked for it:

- **Peers, trackers and the DHT network** learn your IP address and which torrents you take part in.
  That is how BitTorrent works. Settings, *Network*, can send all of it through a VPN or a proxy.
- **GitHub** is asked twice a day whether there is a new version. Settings, *App*, turns it off.
- **Feeds and web links** you add are fetched from the sites they are on.

Everything Roy remembers stays in its data folder on your computer. Removing the program does not
touch your downloads.
