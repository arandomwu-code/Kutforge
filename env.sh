# Where the codec libraries live (made by codecs/build.sh). `source env.sh` before cargo.
KF_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export KF_CODECS=${KF_CODECS:-$KF_ROOT/codecs}
export FFMPEG_DIR=$KF_CODECS/out-linux
export LD_LIBRARY_PATH=$FFMPEG_DIR/lib
