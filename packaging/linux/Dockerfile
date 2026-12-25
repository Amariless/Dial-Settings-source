# Where the packages are built: Ubuntu 22.04 has an old glibc (2.35), so the
# program also opens in Debian 12, Mint 21 and everything newer. Rust comes
# from its official image, without running downloaded installers.
FROM rust:1.98-slim-bullseye AS rust

FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -q && apt-get install -y -q --no-install-recommends \
      appstream build-essential ca-certificates desktop-file-utils file \
      libfontconfig-dev pkg-config rpm squashfs-tools zstd \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rust /usr/local/rustup/ /usr/local/rustup/
COPY --from=rust /usr/local/cargo/bin/ /usr/local/cargo/bin/
ENV RUSTUP_HOME=/usr/local/rustup PATH=/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin
# What opens the AppImage. Static: it doesn't need libfuse2, which many
# distributions no longer carry. Fixed version, checked by its sum.
ADD https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 /opt/appimage-runtime
RUN echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  /opt/appimage-runtime" | sha256sum -c && chmod 644 /opt/appimage-runtime
WORKDIR /src
