#!/usr/bin/env bash
# Starts the built app with a torrent from a local swarm, checks that it stays up and
# takes screenshots. Runs on all three systems in CI.
set -euo pipefail
cd "$(dirname "$0")/.."

mkdir -p smoke
(cd src-tauri && cargo build --release --example local_swarm)
ext=""; [[ "${OS:-}" == Windows_NT ]] && ext=.exe
src-tauri/target/release/examples/local_swarm$ext smoke/swarm 300 > smoke/swarm.log 2>&1 &
swarm=$!
trap 'kill $swarm 2>/dev/null || true' EXIT
for _ in $(seq 60); do [[ -s smoke/swarm.log ]] && break; sleep 1; done
cat smoke/swarm.log
torrent="$PWD/smoke/swarm/demo.torrent"
[[ -n "$ext" ]] && torrent=$(cygpath -w "$torrent")

run=()
if [[ "$(uname)" == Linux && -z "${DISPLAY:-}" ]]; then
  export DISPLAY=:88
  Xvfb :88 -screen 0 1200x800x24 > /dev/null 2>&1 & sleep 1
  openbox > /dev/null 2>&1 & sleep 1
  run=(dbus-run-session --)
fi

shot() {
  case "$(uname)" in
    Linux) import -window root "smoke/$1.png" ;;
    Darwin) screencapture -x "smoke/$1.png" ;;
    *) powershell -NoProfile -Command "
         Add-Type -AssemblyName System.Windows.Forms, System.Drawing
         \$b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
         \$i = New-Object Drawing.Bitmap \$b.Width, \$b.Height
         [Drawing.Graphics]::FromImage(\$i).CopyFromScreen(\$b.Location, [Drawing.Point]::Empty, \$b.Size)
         \$i.Save('$(cygpath -w "$PWD")\\smoke\\$1.png')" ;;
  esac || echo "no screenshot here"
}

RUST_LOG=warn ${run[@]+"${run[@]}"} src-tauri/target/release/roy$ext "$torrent" > smoke/app.log 2>&1 &
app=$!
sleep 15
shot add
kill -0 $app || { cat smoke/app.log; echo "Roy is not running"; exit 1; }
! grep -E "panicked|engine did not start" smoke/app.log
echo "Roy is up"
kill $app 2>/dev/null || true
