#!/bin/bash
# Sources of the ffmpeg program Kutforge exports with on Linux, by checksum.
# The same FFmpeg 6.1.1 as on Windows. Built here because the ready-made one
# for Linux knows no graphics card.
set -e; cd "$(dirname "$0")"
get() { [ -d "$1" ] && return; curl -fL -o "$1.tgz" "$2"; echo "$3  $1.tgz" | sha256sum -c; mkdir "$1"; tar xzf "$1.tgz" -C "$1" --strip-components=1; }
get src_exp https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n6.1.1.tar.gz 7c1ebea95d815e49c1e60c7ee816410dec73a81b8ac002b276780d2f9048e598
get src_x265 https://bitbucket.org/multicoreware/x265_git/get/3.6.tar.gz 206329b9599c78d06969a1b7b7bb939f7c99a459ab283b2e93f76854bd34ca7b
get src_vpx https://github.com/webmproject/libvpx/archive/refs/tags/v1.14.1.tar.gz 901747254d80a7937c933d03bd7c5d41e8e6c883e0665fadcb172542167c7977
get src_opus https://github.com/xiph/opus/releases/download/v1.5.2/opus-1.5.2.tar.gz 65c1d2f78b9f2fb20082c38cbe47c951ad5839345876e46941612ee87f9a7ce1
get src_lame https://deb.debian.org/debian/pool/main/l/lame/lame_3.100.orig.tar.gz ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
# x264 has no archives with fixed checksums; a commit is its own checksum.
[ -d src_x264 ] || { git init -q src_x264; git -C src_x264 fetch -q --depth 1 https://code.videolan.org/videolan/x264.git 31e19f92f00c7003fa115047ce50978bc98c3a0d; git -C src_x264 checkout -q FETCH_HEAD; }
