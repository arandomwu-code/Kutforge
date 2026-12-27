#!/bin/bash
# Kutforge codec libraries (LGPL parts of FFmpeg only: decoders, scaler, resampler).
# usage: build.sh linux|win
set -e
T=$1; R=$(cd "$(dirname "$0")" && pwd); P=$R/out-$T; B=$R/build-$T; mkdir -p $P $B
export PKG_CONFIG_LIBDIR=$P/lib/pkgconfig
# These libraries read files of strangers. Should one of them ever write past its place, the
# compiler's guards end the program instead of letting it carry on.
[ $T = linux ] && export CFLAGS="${CFLAGS:-} -fstack-protector-strong -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=2" LDFLAGS="${LDFLAGS:-} -Wl,-z,relro,-z,now"
X=""; [ $T = win ] && X=x86_64-w64-mingw32-
M=""; [ $T = win ] && M="--cross-file $R/mingw.cross"
[ -f $P/lib/pkgconfig/dav1d.pc ] || { meson setup $B/dav1d $R/src_dav1d --prefix=$P --libdir=lib --buildtype=release --default-library=static -Denable_tools=false -Denable_tests=false $M && ninja -C $B/dav1d install; }
mkdir -p $B/ff && cd $B/ff
C="--prefix=$P --disable-static --enable-shared --disable-programs --disable-doc --disable-network --disable-autodetect --enable-libdav1d --disable-avdevice --disable-avfilter --disable-postproc --disable-encoders --disable-muxers --disable-debug --pkg-config=pkg-config --pkg-config-flags=--static --disable-protocols --enable-protocol=file --enable-zlib"
# Only what an editor meets. A hostile file can name any decoder that is built in,
# and most of FFmpeg's 500 are for old games and players: they stay out.
V=h264,hevc,av1,libdav1d,vp8,vp9,mpeg1video,mpeg2video,mpegvideo,mpeg4,msmpeg4v1,msmpeg4v2,msmpeg4v3,h263,h263p,flv,wmv1,wmv2,wmv3,vc1,mjpeg,prores,dnxhd,dvvideo,theora,cfhd,ffv1,huffyuv,ffvhuff,utvideo,magicyuv,qtrle,png,rawvideo,v210,gif
A=aac,aac_fixed,aac_latm,mp1float,mp2float,mp3float,ac3,eac3,dca,truehd,mlp,flac,alac,opus,vorbis,wmav1,wmav2,wmapro,wmalossless,amrnb,amrwb,adpcm_ms,adpcm_ima_wav,adpcm_ima_qt,gsm,gsm_ms,pcm_s8,pcm_u8,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_s32be,pcm_f32le,pcm_f32be,pcm_f64le,pcm_f64be,pcm_alaw,pcm_mulaw,pcm_dvd,pcm_bluray,pcm_s16le_planar,pcm_s24le_planar,pcm_s32le_planar
D=mov,matroska,avi,asf,flv,live_flv,mpegps,mpegts,mpegtsraw,mpegvideo,m4v,h264,hevc,ogg,mp3,wav,w64,aac,flac,aiff,amr,amrnb,amrwb,mxf,dv,caf,ac3,eac3,gif
C="$C --disable-decoders --enable-decoder=$V,$A --disable-demuxers --enable-demuxer=$D"
if [ $T = win ]; then cp /usr/x86_64-w64-mingw32/lib/libz.a $P/lib/  # found before libz.dll.a, so there is no zlib1.dll
  $R/src_ff/configure $C --arch=x86_64 --target-os=mingw32 --cross-prefix=$X --enable-w32threads --enable-d3d11va --extra-ldflags="-static-libgcc -L$P/lib"
else
  # Reading videos with the graphics card: VA-API for AMD and Intel, CUVID for NVIDIA. Neither
  # is linked: va-stub and the NVIDIA headers look for the driver when it is asked for.
  $R/va-stub/make.sh $P; cp -r $R/src_nv/include $P/ && sed "s|@@PREFIX@@|$P|" $R/src_nv/ffnvcodec.pc.in > $P/lib/pkgconfig/ffnvcodec.pc
  export CFLAGS="${CFLAGS:-} -I$P/include"
  $R/src_ff/configure $C --enable-pthreads --enable-vaapi --enable-ffnvcodec --enable-cuvid --enable-nvdec ${KF_FF_EXTRA:-}
  # Without this one every AMD and Intel card would be passed over in silence.
  grep -q 'HAVE_VAAPI_DRM 1' config.h || { echo "VA-API cannot open a card"; exit 1; }; fi
make -j$(nproc) && make install
echo FF_OK $T
