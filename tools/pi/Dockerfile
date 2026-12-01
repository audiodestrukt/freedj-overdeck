# Cross-build Overdeck and the freedj plugin for a 64-bit Raspberry Pi
# (aarch64, glibc 2.36 = Pi OS Bookworm or later).  cmake, g++ and libclang are
# for Ableton Link (rusty_link); the rest is ALSA, SDL2 and libusb for freedj.
#   tools/pi/build.sh
FROM rust:1-bookworm
RUN dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      g++-aarch64-linux-gnu cmake libclang-dev pkg-config \
      libasound2-dev:arm64 libsdl2-dev:arm64 libusb-1.0-0-dev:arm64 \
 && rm -rf /var/lib/apt/lists/*
RUN rustup toolchain install stable --profile minimal --component rustfmt,clippy \
 && rustup target add --toolchain stable aarch64-unknown-linux-gnu \
 && chmod -R a+rwX /usr/local/rustup
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--target=aarch64-linux-gnu -I/usr/aarch64-linux-gnu/include" \
    PKG_CONFIG_ALLOW_CROSS=1 \
    PKG_CONFIG_PATH_aarch64_unknown_linux_gnu=/usr/lib/aarch64-linux-gnu/pkgconfig \
    CARGO_HOME=/cargo-home \
    RUSTUP_TOOLCHAIN=stable \
    RUSTUP_AUTO_INSTALL=0
