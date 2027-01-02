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

Roy has no accounts, no telemetry and no server of its own, and sends nothing to its authors. What
it sends to others, and why: [privacy.md](privacy.md).

This program will not transfer any information to other networked systems unless specifically
requested by the user or the person installing or operating it, except for the question to GitHub
whether there is a new version, which Settings, *App*, turns off.
