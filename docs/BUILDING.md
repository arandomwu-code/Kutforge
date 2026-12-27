# Building Kutforge

On Linux (or WSL on Windows). Needs Rust 1.92 or newer, clang, nasm, meson, ninja, pkg-config, curl,
zlib and ALSA headers; for the Windows program also mingw-w64, libz-mingw-w64-dev and
`rustup target add x86_64-pc-windows-gnu`.

```
codecs/fetch.sh                 # sources of FFmpeg 7.1.6 (with later repairs) and dav1d 1.6.0, by checksum
codecs/build.sh win             # or: linux
source env-win.sh
cargo build --release -p kutforge --target x86_64-pc-windows-gnu
```

Both downloads, `Setup.exe` and the zip, out of that (in a new shell for the packer itself):

```
source env-win.sh; cargo build --release -p kutforge-setup --target x86_64-pc-windows-gnu
source env.sh;     cargo build --release -p kutforge-setup
codecs/fetch-ffmpeg-exe.sh folder; windows/pack.sh folder        # dist/win
```

`Kutforge.exe` needs next to it the five DLLs of `codecs/out-win/bin` and `ffmpeg.exe`.
The list of files it installs and removes is `FILES` in `crates/setup/src/files.rs`.

For development on Linux: `codecs/build.sh linux; source env.sh; KUTFORGE_FFMPEG=/path/to/ffmpeg cargo run -p kutforge`.

## The Linux program

Built in a container with an old system (AlmaLinux 8, glibc 2.28), so that it runs on that and
everything newer. Needs docker, and outside the container squashfs-tools, ImageMagick, python3 and dpkg-deb.

```
docker build -t kf-build linux
codecs/fetch.sh; codecs/fetch-ffmpeg-linux.sh          # sources, by checksum; linux/build.sh runs
                                                       # codecs/build.sh and codecs/build-ffmpeg-linux.sh
docker run --rm -v "$PWD:/src" -w /src kf-build linux/build.sh   # needs Rust in the container or ~/.cargo and ~/.rustup mounted
linux/pack.sh /path/to/runtime-x86_64                  # dist/out: AppImage, deb, rpm, Arch package, tar.gz
```

The runtime is the start of every AppImage: `scripts/docker/build-with-docker.sh` of
github.com/AppImage/type2-runtime builds it (used: commit fedfad51acc2860b2916a1eef32ba4a500ff31ef).

What differs from Windows, and where:

| | Windows | Linux |
|---|---|---|
| Reading video with the card | D3D11 | VA-API (AMD, Intel), CUVID (NVIDIA): `ff.rs`, `cards.rs` |
| Encoding with the card | NVENC, QSV, AMF | NVENC, VA-API: `export.rs` |
| Drawing | Vulkan, then Direct3D 12 | Vulkan, then OpenGL: `gpu.rs` |
| No sleep during an export, show a file | system calls | D-Bus: `bus.rs` |
| Icon colour in the menu | shortcut | desktop entry: `shortcut.rs` |
| Files dragged onto the window | window library | the same on X11; on Wayland `drops.rs` |
| Settings and temporary files | private folders of the system | folders made private: `private_dir`, `Scratch` |
| Paths of other people's projects | no network shares, no devices | no `/net`, `/dev`, `/proc`, `/sys`, and only names that are text: `safety.rs` |
| Hidden window | asks the system | notices that nobody asks for pictures: `unseen` in `app.rs` |

Traps on Wayland: KDE tells only the first `wl_data_device` of a program about a drag, GNOME only
the last, and sway takes it as a refusal when one of two offers is destroyed early. `drops.rs`
therefore asks twice. Test all three after changing it.

`codecs/va-stub` keeps libva optional: the codecs look for it when a card is asked for.

## Tests

`source env.sh; KUTFORGE_FFMPEG=/path/to/ffmpeg cargo test --workspace`

The drawing tests need a Vulkan driver (Mesa's software driver will do).
`KF_SEEDS=9000 cargo test -p kf-core` runs more random editing sessions.

`KF_ROUNDS=60 cargo test -p kf-core --test hostile` attacks packages, captions, settings and
projects for longer. `cargo run -p kf-engine --example hostile media|image|font folder seconds seed`
damages the files of a folder and opens them; `project x seconds seed` twists projects, then
opens, draws and plays them.

## How it is put together

| Crate | What it holds |
|---|---|
| `crates/core` | what a project is, every editing operation, undo, saving, opening 4.x projects, packages. No graphics, no codecs. |
| `crates/engine` | reading media, the GPU compositor (`compose.wgsl`), text, sound, playback, export. |
| `crates/app` | the window. |
| `crates/setup` | the Windows installer and uninstaller. |
| `linux` | build container, packages, menu entry and README for Linux. |

Rules worth keeping:

- Preview and export use the same `Scene` and the same compositor. Never draw anything in only one of them.
- Every edit goes through `App::edit`, which keeps undo and autosave right, and through `Project` methods, which keep the timeline valid (`Project::check`).
- Files are never trusted. Look in `codecs/build.sh` before adding a format: only the decoders an editor needs are built in. `ffmpeg.exe` never opens a user's file; it only gets finished pictures and sound through a pipe.
- The program is offline. FFmpeg is built without network support and may only open plain files.
- x264 and x265 are GPL and are never linked: they live in the separate `ffmpeg` program. Only the LGPL parts of FFmpeg are linked, as DLLs.
- Text from files (projects, captions) is data: limits and allowed characters are in `safety.rs` and `sanitize`.
