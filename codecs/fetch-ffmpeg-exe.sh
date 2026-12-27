#!/bin/bash
# The ffmpeg program Kutforge exports with on Windows: same file and same
# checksums as Kutforge 4.3.3.  usage: fetch-ffmpeg-exe.sh target-folder
set -e; mkdir -p "$1"; cd "$1"; U=https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1
curl -fL -o ffmpeg.gz $U/ffmpeg-win32-x64.gz
echo "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77  ffmpeg.gz" | sha256sum -c
gunzip -c ffmpeg.gz > ffmpeg.exe; rm ffmpeg.gz
echo "04e1307997530f9cf2fe35cba2ca7e8875ca91da02f89d6c7243df819c94ad00  ffmpeg.exe" | sha256sum -c
curl -fL -o ffmpeg-LICENSE.txt $U/win32-x64.LICENSE
