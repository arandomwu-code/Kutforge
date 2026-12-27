#!/bin/bash
# Makes the two Windows downloads (Setup.exe and zip) on Linux out of the finished parts:
#   codecs/build.sh win; source env-win.sh
#   cargo build --release -p kutforge -p kutforge-setup --target x86_64-pc-windows-gnu
#   (in a new shell) source env.sh; cargo build --release -p kutforge-setup
#   codecs/fetch-ffmpeg-exe.sh folder; windows/pack.sh folder
set -euo pipefail
F=$(realpath "$1"); S=$(cd "$(dirname "$0")/.." && pwd); O=$S/dist/win; V=$(sed -n 's/^version = "\(.*\)"/\1/p' "$S/Cargo.toml" | head -1)
B=$S/target/x86_64-pc-windows-gnu/release; N="Kutforge ${V%.*}"; D="$O/$N"; rm -rf "$O"; mkdir -p "$D/licenses"
cp "$B/kutforge.exe" "$D/Kutforge.exe"; cp "$S"/codecs/out-win/bin/*.dll "$D/"; cp "$F/ffmpeg.exe" "$D/"
echo "04e1307997530f9cf2fe35cba2ca7e8875ca91da02f89d6c7243df819c94ad00  $D/ffmpeg.exe" | sha256sum -c
sed 's/$/\r/' "$S/README.md" > "$D/README.txt"; cp "$S/LICENSE" "$D/licenses/Kutforge LICENSE.txt"
cp "$S/codecs/src_ff/COPYING.LGPLv2.1" "$D/licenses/FFmpeg libraries LGPL.txt"; cp "$S/codecs/src_dav1d/COPYING" "$D/licenses/dav1d BSD.txt"
cp "$F/ffmpeg-LICENSE.txt" "$D/licenses/ffmpeg.exe GPL.txt"; cp "$S"/crates/engine/assets/*OFL* "$D/licenses/"
cp "$S/windows/parts.txt" "$D/licenses/About the parts.txt"
python3 "$S/linux/licenses.py" "$D/licenses/Rust libraries.txt" x86_64-pc-windows-gnu
"$S/target/release/kutforge-setup" "$B/kutforge-setup.exe" "$D" "$O/Kutforge $V Setup.exe"
(cd "$O"; zip -qr "Kutforge $V Windows.zip" "$N"); ls -la "$O" "$D" "$D/licenses"
