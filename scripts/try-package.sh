#!/usr/bin/env bash
# Installs the package for this system the way a user would, starts the installed program
# and waits for its window. For throwaway machines in CI.
set -euo pipefail
out=$1
mkdir -p smoke

case "$(uname)" in
  Linux)
    sudo apt-get install -y "./$(ls "$out"/*.deb)"
    app=/usr/bin/roy
    grep -q 'x-scheme-handler/magnet' /usr/share/applications/*oy.desktop
    grep -q 'application/x-bittorrent' /usr/share/applications/*oy.desktop
    export DISPLAY=:87
    Xvfb :87 -screen 0 1200x800x24 > /dev/null 2>&1 & sleep 1
    openbox > /dev/null 2>&1 & sleep 1
    run=(dbus-run-session --)
    ;;
  Darwin)
    hdiutil attach -quiet -nobrowse -mountpoint /tmp/roy-dmg "$(ls "$out"/*.dmg)"
    cp -R /tmp/roy-dmg/Roy.app /Applications/
    hdiutil detach -quiet /tmp/roy-dmg
    app=/Applications/Roy.app/Contents/MacOS/roy
    codesign --verify --deep --strict /Applications/Roy.app
    lipo -archs "$app" | grep -q x86_64 && lipo -archs "$app" | grep -q arm64
    plutil -extract NSLocalNetworkUsageDescription raw /Applications/Roy.app/Contents/Info.plist
    plutil -p /Applications/Roy.app/Contents/Info.plist | grep -q magnet
    run=()
    ;;
  *)
    setup=$(cygpath -w "$(ls "$PWD/$out"/*-setup.exe)")
    powershell -NoProfile -Command "Start-Process -Wait '$setup' -ArgumentList '/S'"
    app="$(cygpath -u "$LOCALAPPDATA")/Roy/roy.exe"
    powershell -NoProfile -Command "(Get-ItemProperty 'HKCU:\\Software\\Classes\\magnet\\shell\\open\\command').'(default)'"
    run=()
    ;;
esac

RUST_LOG=warn,roy_lib=info ${run[@]+"${run[@]}"} "$app" > smoke/installed.log 2>&1 &
for _ in $(seq 60); do grep -q "window shown" smoke/installed.log && break; sleep 1; done
sleep 3
case "$(uname)" in
  Linux) import -window root smoke/installed.png ;;
  Darwin) screencapture -x smoke/installed.png || true ;;
esac
cat smoke/installed.log
grep -q "window shown" smoke/installed.log || { echo "The installed program did not show its window"; exit 1; }
echo "Installed and running"
