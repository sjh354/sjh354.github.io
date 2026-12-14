FROM rust:1.96.1-bookworm
COPY rust-toolchain.toml /tmp/toolchain/
RUN cd /tmp/toolchain && rustup toolchain install \
    && mkdir -p "$CARGO_HOME/registry" "$CARGO_HOME/git" \
    && chown -R 1000:1000 "$CARGO_HOME"
