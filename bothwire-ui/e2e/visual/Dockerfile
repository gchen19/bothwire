# Where the screenshots in baseline/ are made and compared: scripts/visual.sh.
#
# A pixel depends on the fonts, WebKitGTK, Cairo, FreeType and Mesa that drew it.
# All of them come from the Ubuntu archive as it was at SNAPSHOT, so the same
# machine is built today and next year. Changing anything here can move every
# pixel: do it in a commit of its own, with new baselines.
FROM ubuntu:24.04@sha256:786a8b558f7be160c6c8c4a54f9a57274f3b4fb1491cf65146521ae77ff1dc54

ARG SNAPSHOT=20261215T000000Z
ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8

# The snapshot server is HTTPS only, and the base image has no certificates.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
 && apt-get update --snapshot "$SNAPSHOT" \
 && apt-get install -y --no-install-recommends --allow-downgrades --snapshot "$SNAPSHOT" \
      build-essential curl file pkg-config procps python3 xz-utils \
      libpango1.0-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
      libwebkit2gtk-4.1-dev libudev-dev webkit2gtk-driver xauth xvfb \
      fonts-dejavu-core fonts-dejavu-mono \
 && rm -rf /var/lib/apt/lists/*

# From bothwire-ui/.node-version.
ARG NODE_VERSION
RUN cd /tmp && name="node-v$NODE_VERSION-linux-x64.tar.xz" \
 && curl -fsSLO "https://nodejs.org/dist/v$NODE_VERSION/$name" \
 && curl -fsSL "https://nodejs.org/dist/v$NODE_VERSION/SHASUMS256.txt" | grep " $name\$" | sha256sum -c - \
 && tar -xJf "$name" -C /usr/local --strip-components=1 && rm "$name"

# rustup only: rust-toolchain.toml says which Rust, and it is installed on first use.
RUN curl -fsSLo /tmp/rustup-init https://static.rust-lang.org/rustup/archive/1.29.3/x86_64-unknown-linux-gnu/rustup-init \
 && echo "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55  /tmp/rustup-init" | sha256sum -c - \
 && chmod +x /tmp/rustup-init \
 && CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/tmp/rustup /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain none \
 && ln -s /usr/local/cargo/bin/* /usr/local/bin/ && rm -rf /tmp/rustup /tmp/rustup-init
