FROM --platform=$BUILDPLATFORM node:26-bookworm-slim AS web
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web ./
RUN npm run build

FROM --platform=$BUILDPLATFORM rust:1.96.1-bookworm AS builder
ARG CARGO_BUILD_JOBS=4
ARG TARGETARCH
WORKDIR /app
COPY rust-toolchain.toml ./
RUN rustup toolchain install \
    && if [ "$TARGETARCH" = "amd64" ] && [ "$(uname -m)" != "x86_64" ]; then \
        apt-get update && apt-get install -y --no-install-recommends gcc-x86-64-linux-gnu libc6-dev-amd64-cross \
        && rm -rf /var/lib/apt/lists/* \
        && rustup target add x86_64-unknown-linux-gnu; \
    fi
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates
COPY static ./static
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    if [ "$TARGETARCH" = "amd64" ] && [ "$(uname -m)" != "x86_64" ]; then \
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
        cargo build --release --locked --target x86_64-unknown-linux-gnu \
        && cp target/x86_64-unknown-linux-gnu/release/blog /usr/local/bin/blog; \
    else \
        cargo build --release --locked \
        && cp target/release/blog /usr/local/bin/blog; \
    fi

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 1000 app \
    && mkdir -p /data/media /data/books \
    && chown app:app /data/media /data/books
USER app
COPY --from=builder /usr/local/bin/blog /usr/local/bin/blog
COPY --from=web /app/web/dist /usr/share/blog/assets
EXPOSE 80
HEALTHCHECK --interval=10s --timeout=3s --start-period=10s --retries=5 \
    CMD curl -fsS http://127.0.0.1:80/health || exit 1
ENV BIND_ADDR=0.0.0.0:80 MEDIA_DIR=/data/media BOOKS_DIR=/data/books ASSETS_DIR=/usr/share/blog/assets RUST_LOG=info
ENTRYPOINT ["blog"]
CMD ["serve"]
