#!/bin/bash
# The ffmpeg program Kutforge exports with on Linux: FFmpeg 6.1.1 with x264, x265, libvpx,
# Opus and LAME inside (GPL 2 or later), and the graphics cards' encoders looked for when
# they are asked for. Sources: codecs/fetch-ffmpeg-linux.sh. Result: codecs/out-ffmpeg/bin/ffmpeg.
set -euo pipefail
R=$(cd "$(dirname "$0")" && pwd); P=$R/out-ffmpeg; B=$R/build-ffmpeg; J=-j$(nproc); mkdir -p "$P/lib/pkgconfig" "$B"
export PKG_CONFIG_LIBDIR=$P/lib/pkgconfig
export CFLAGS="-O2 -fPIC -fstack-protector-strong"; export CXXFLAGS="$CFLAGS"
# Not the version of whatever project these folders lie in.
export GIT_CEILING_DIRECTORIES=$R
at() { mkdir -p "$B/$1"; cd "$B/$1"; }
[ -f "$P/lib/libx264.a" ] || { at x264; "$R/src_x264/configure" --prefix="$P" --enable-static --enable-pic --disable-cli --disable-opencl; make $J; make install; }
[ -f "$P/lib/libx265.a" ] || { at x265; cmake "$R/src_x265/source" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$P" -DLIB_INSTALL_DIR=lib -DENABLE_SHARED=OFF -DENABLE_CLI=OFF -DENABLE_LIBNUMA=OFF -DENABLE_PIC=ON; make $J; make install; }
[ -f "$P/lib/libvpx.a" ] || { at vpx; "$R/src_vpx/configure" --prefix="$P" --target=x86_64-linux-gcc --enable-pic --enable-runtime-cpu-detect --disable-examples --disable-tools --disable-docs --disable-unit-tests --disable-shared --disable-vp8 --enable-vp9 --disable-vp9-decoder; make $J; make install; }
[ -f "$P/lib/libopus.a" ] || { at opus; "$R/src_opus/configure" --prefix="$P" --disable-shared --with-pic --disable-doc --disable-extra-programs; make $J; make install; }
[ -f "$P/lib/libmp3lame.a" ] || { at lame; "$R/src_lame/configure" --prefix="$P" --disable-shared --with-pic --disable-frontend --disable-decoder; make $J; make install; }
# AMD and Intel (VA-API) and NVIDIA (NVENC): neither is linked, so ffmpeg starts without them.
"$R/va-stub/make.sh" "$P"; cp -r "$R/src_nv/include" "$P/"; sed "s|@@PREFIX@@|$P|" "$R/src_nv/ffnvcodec.pc.in" > "$P/lib/pkgconfig/ffnvcodec.pc"
at ffmpeg
export CFLAGS="$CFLAGS -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=2 -I$P/include"
"$R/src_exp/configure" --prefix="$P" --enable-gpl --disable-shared --enable-static --disable-doc --disable-debug --disable-ffplay --disable-ffprobe \
  --disable-network --disable-autodetect --disable-indevs --enable-indev=lavfi --disable-outdevs --enable-zlib --enable-pic --enable-libx264 --enable-libx265 --enable-libvpx --enable-libopus --enable-libmp3lame \
  --enable-vaapi --enable-ffnvcodec --enable-nvenc --pkg-config=pkg-config --pkg-config-flags=--static \
  --extra-ldflags="-L$P/lib -static-libstdc++ -static-libgcc -Wl,-z,relro,-z,now -pie" --extra-libs="-lpthread -lm -ldl"
# Without these an AMD or Intel card would be passed over in silence.
grep -q 'HAVE_VAAPI_DRM 1' config.h || { echo "VA-API cannot open a card"; exit 1; }
for e in libx264 libx264rgb libx265 libvpx-vp9 libopus libmp3lame prores_aw aac gif h264_nvenc hevc_nvenc h264_vaapi hevc_vaapi; do grep -q "ENCODER 1" <(grep -i "CONFIG_${e//-/_}_ENCODER" config_components.h) || { echo "no $e"; exit 1; }; done
# (`lavfi` makes the picture a card is tried out with: without it no card would ever be used.)
grep -q 'CONFIG_LAVFI_INDEV 1' config_components.h || { echo "no lavfi"; exit 1; }
make $J ffmpeg; mkdir -p "$P/bin"; install -s -m755 ffmpeg "$P/bin/ffmpeg"
echo "FFMPEG_OK $("$P/bin/ffmpeg" -v error -encoders | grep -c '^ [VA]') encoders"
