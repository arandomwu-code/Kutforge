# The computer Kutforge for Linux is built on. An old one on purpose: programs
# run on systems as new as the one they were built on, or newer (glibc 2.28).
FROM almalinux:8
ARG CA=/etc/pki/tls/certs/ca-bundle.crt
COPY ca-bundle.crt* /tmp/
RUN if [ -s /tmp/ca-bundle.crt ]; then cp /tmp/ca-bundle.crt /etc/pki/ca-trust/source/anchors/ && update-ca-trust; fi
# (clang 18: the generator of the FFmpeg bindings misreads newer ones.)
RUN dnf -y -q install epel-release && dnf -y -q --enablerepo=powertools install gcc-toolset-14-gcc-c++ gcc-toolset-14-binutils clang-18.1.8 clang-devel-18.1.8 make cmake nasm meson ninja-build pkgconf-pkg-config \
  alsa-lib-devel libva-devel zlib-devel zlib-static patchelf git diffutils perl which file bzip2 xz python3 && dnf clean all
ENV PATH=/opt/rh/gcc-toolset-14/root/usr/bin:/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
