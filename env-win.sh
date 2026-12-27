# Cross-building Kutforge for Windows from Linux:  source env-win.sh && cargo build --release -p kutforge --target x86_64-pc-windows-gnu
. "$(dirname "${BASH_SOURCE[0]}")/env.sh"; unset LD_LIBRARY_PATH
export FFMPEG_DIR=$KF_CODECS/out-win
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export BINDGEN_EXTRA_CLANG_ARGS="--target=x86_64-w64-mingw32 --sysroot=/usr/x86_64-w64-mingw32 -I/usr/x86_64-w64-mingw32/include"
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++ AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
