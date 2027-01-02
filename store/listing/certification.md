# Notes for certification

Paste into *Submission options*.

## Why runFullTrust

Roy is a Win32 desktop program (Rust, with the interface in WebView2) packed as MSIX. It needs full trust to write downloads to any folder the user picks, to keep many peer connections open from a native network engine, to bind them to the network interface of a VPN that the user picks, and to stay in the notification area. It needs no administrator rights, installs no drivers or services, and does not change system settings.

## Notes

Roy is a BitTorrent client: a general tool for transferring files. It has no search, no catalogue and no links to content, and hosts nothing. No account is needed.

How to test:
1. Open https://cdimage.debian.org/debian-cd/current/amd64/bt-cd/ and download the .torrent file of the "netinst" image. This is the official free Debian Linux installer.
2. Open the file with Roy, or press "Add torrent" and choose it.
3. Press "Download". The download starts within a minute.
4. Closing the window keeps Roy in the notification area. Right-click the icon and choose "Quit" to end it.

If Windows Firewall asks about incoming connections, either answer is fine: Roy works without them.

The program depends on the Microsoft Edge WebView2 Runtime, which is part of Windows 11. The description says so at the beginning.

"Start when I log in" is off until the user turns it on in Settings, App. Roy does not update itself: updates come only from the Store.

Source code: https://github.com/aetheronllc/roy
