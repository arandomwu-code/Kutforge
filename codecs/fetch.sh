#!/bin/bash
# Fetches the sources of the codec libraries (checked against fixed hashes).
set -e; cd "$(dirname "$0")"
get() { [ -d "$1" ] && return; curl -fL -o "$1.tgz" "$2"; echo "$3  $1.tgz" | sha256sum -c; mkdir "$1"; tar xzf "$1.tgz" -C "$1" --strip-components=1; }
# FFmpeg 7.1.6 and the repairs made to that version since (up to 20 December 2026): reading an H.265
# file could go past the end of a table. No archive has them yet; a commit is its own checksum.
[ -d src_ff ] || { git init -q src_ff; git -C src_ff fetch -q --depth 1 https://github.com/FFmpeg/FFmpeg 186ab6ca57c2c0cde23160e25fe0abcd7b61e190; git -C src_ff checkout -q FETCH_HEAD; }
get src_dav1d https://github.com/videolan/dav1d/archive/refs/tags/1.6.0.tar.gz e3793e721f13318e5793f6c6d38dd4584a53870b24a39af76f1ad2cb2c6d294a
get src_nv https://github.com/FFmpeg/nv-codec-headers/archive/refs/tags/n11.1.5.3.tar.gz 7e7fe9ecd3cb517698a7dde7885935f8616d13c6382dfd722bf3652a985d7fe1
