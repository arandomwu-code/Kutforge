#!/bin/bash
# The finished Linux program: target/release/{kutforge,ffmpeg,lib/}. Run it inside the
# container of linux/Dockerfile, after codecs/fetch.sh and codecs/fetch-ffmpeg-linux.sh.
set -euo pipefail; cd "$(dirname "$0")/.."
[ -f codecs/out-linux/lib/libavcodec.so.61 ] || codecs/build.sh linux
[ -x codecs/out-ffmpeg/bin/ffmpeg ] || codecs/build-ffmpeg-linux.sh
set +u; . ./env.sh; set -u
# Its codecs are looked for next to the program and nowhere else first.
export RUSTFLAGS='-C link-arg=-Wl,-rpath,$ORIGIN/lib -C link-arg=-Wl,--disable-new-dtags'
export CARGO_TARGET_DIR=$PWD/target
cargo build --release --locked -p kutforge
O=target/release; rm -rf $O/lib; mkdir -p $O/lib
for n in avcodec.so.61 avformat.so.61 avutil.so.59 swresample.so.5 swscale.so.8; do cp -L codecs/out-linux/lib/lib$n $O/lib/; strip --strip-unneeded $O/lib/lib$n; patchelf --force-rpath --set-rpath '$ORIGIN' $O/lib/lib$n; done
cp codecs/out-ffmpeg/bin/ffmpeg $O/ffmpeg
echo "newest glibc asked for: $(objdump -T $O/kutforge $O/ffmpeg $O/lib/* | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)"
