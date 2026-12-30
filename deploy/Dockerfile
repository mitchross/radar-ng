# radar images. One Dockerfile, three published targets, all built from the same `radar` binary:
#
#   --target api          ghcr.io/mitchross/radar-ng-tile-server      (CMD: radar api)
#   --target worker       ghcr.io/mitchross/radar-ng-temporal-worker  (CMD: radar worker; role from WORKER_ROLE)
#   --target open-meteo   ghcr.io/mitchross/radar-ng-open-meteo-worker (Open-Meteo base + radar; CMD: radar worker --role open-meteo)
#
# Each target keeps the contract the deployments rely on: port, env names, uid, and the probe
# helpers the cluster manifests exec (`sh`, `find`, `test` from busybox).
#
# Build context is the repository root (it reads rust/ and web/):
#   docker build -f deploy/Dockerfile --target api -t radar-ng-tile-server:local .
#
# Layout the build expects inside the context:
#   rust/                     Cargo workspace (Cargo.lock committed; built with --locked)
#   rust/assets/basemap/styles/   bundled map styles copied to /srv/basemap/styles
#   rust/assets/basemap/fetch-glyphs.sh   glyph fetcher, pinned commit below
#   web/                      the web radar; its Vite build is copied to /srv/web in the api target
#
# Pins:
#   BUILDER_IMAGE    debian bookworm (glibc 2.36, same as the distroless runtime); rustup installs the
#                    toolchain pinned in rust/rust-toolchain.toml
#   RUNTIME_IMAGE    distroless cc-debian12 matches the builder's glibc; no shell, no package manager
#   busybox          static musl build, used only for container healthchecks (wget / test)
#
# Non-root: the image runs as uid 1000 so the pod securityContext (runAsUser 1000 / fsGroup 1000)
# and the Dockerfile agree.

ARG BUILDER_IMAGE=debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
ARG RUNTIME_IMAGE=gcr.io/distroless/cc-debian12:latest@sha256:e5d81ddde149641e2a9ba55be4545bc125c67de07508b03ba4c22e6eb0ded5aa
ARG BUSYBOX_IMAGE=busybox:1.38-musl@sha256:80e38f9a1b39188b8bdb28879178edb322a4402b081a9aedda1924609decd6f6
ARG ALPINE_IMAGE=alpine:3.24@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf
ARG OPEN_METEO_IMAGE=ghcr.io/open-meteo/open-meteo:1.8.0@sha256:bf94e8b39761b59a91bd04bb926b3834cad00eaf71f1aa64b2fd17fbe987846a
ARG BUN_IMAGE=oven/bun:1.5.0-alpine@sha256:7e147893b5d516a55e86dddb9e2613c9ff255533f43d88ae870f5fc86e897645
# Web radar analytics (Umami). An empty host or website id ships with analytics off. The host is
# also the one third-party origin the api allows in the page's CSP (WEB_ANALYTICS_ORIGIN).
ARG VITE_UMAMI_HOST=""
ARG VITE_UMAMI_WEBSITE_ID=""
# 1 runs the offline Temporal replay gate (every recorded Python history must replay on the Rust
# workflows) before the binary is built. CI sets it to 0 only where the same gate already ran in an
# earlier step.
ARG REPLAY_GATE=1
# `build` compiles radar here. The publish workflow compiles it once on the runner (with a cargo
# cache) and passes RADAR_FROM=prebuilt plus `--build-context radar-bin=<dir holding radar>`.
ARG RADAR_FROM=build

# Static busybox for probes and healthchecks; distroless has no shell. The cluster's worker probes
# exec `sh -c "test $(find /tmp/worker-alive -mmin -3)"`, so sh, find and test are on PATH.
FROM ${BUSYBOX_IMAGE} AS busybox
RUN mkdir -p /out \
    && cp /bin/busybox /out/busybox \
    && for a in sh find test touch wget cat ls sleep; do ln -s busybox /out/$a; done

# Glyphs for the bundled styles, fetched at build time from a pinned commit so no
# client ever loads fonts from a third party.
FROM ${ALPINE_IMAGE} AS glyphs
RUN apk add --no-cache curl
COPY rust/assets/basemap/fetch-glyphs.sh /fetch-glyphs.sh
RUN /fetch-glyphs.sh 028c18f713baecad011301ff7a69acc39bcc2ae7 /glyphs "Noto Sans Regular"

# The web radar: a static Vite build. The .gz copies are what the api serves to gzip clients.
FROM ${BUN_IMAGE} AS web
WORKDIR /app
COPY web/package.json web/bun.lock ./
RUN bun install --frozen-lockfile
COPY web/ ./
ARG VITE_UMAMI_HOST
ARG VITE_UMAMI_WEBSITE_ID
ENV VITE_UMAMI_HOST=$VITE_UMAMI_HOST \
    VITE_UMAMI_WEBSITE_ID=$VITE_UMAMI_WEBSITE_ID
RUN bun run build \
    && find dist -type f \( -name '*.html' -o -name '*.js' -o -name '*.mjs' -o -name '*.css' \
        -o -name '*.svg' -o -name '*.json' -o -name '*.webmanifest' \) -exec gzip -9 -k {} +

FROM ${BUILDER_IMAGE} AS build
# protoc: temporalio's proto build. Rust comes from rustup with the version pinned in
# rust/rust-toolchain.toml, so the image, CI and local builds use one compiler.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev make pkg-config protobuf-compiler libprotobuf-dev \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH \
    PROTOC=/usr/bin/protoc \
    CARGO_TERM_COLOR=never \
    CARGO_INCREMENTAL=0
COPY rust/rust-toolchain.toml /tmp/rust-toolchain.toml
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal \
        --default-toolchain "$(sed -n 's/^channel = "\(.*\)"/\1/p' /tmp/rust-toolchain.toml)"

WORKDIR /src/rust
COPY rust/ ./

# Cache mounts keep crates.io downloads and the target directory between builds. The
# binary is copied out of the (non-persisted) cache mount inside the same RUN.
ARG REPLAY_GATE
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/rust/target,sharing=locked \
    if [ "$REPLAY_GATE" = "1" ]; then \
        cargo test --release --locked -p radar-worker --test replay; \
    fi \
    && cargo build --release --locked -p radar \
    && install -D -m 0755 target/release/radar /out/radar

# Only reached with RADAR_FROM=prebuilt, so a normal build never needs the radar-bin context.
FROM scratch AS prebuilt
COPY --from=radar-bin --chmod=0755 radar /out/radar

FROM ${RADAR_FROM} AS radar

FROM ${RUNTIME_IMAGE} AS runtime

COPY --from=busybox /out/ /usr/local/bin/
COPY --from=radar /out/radar /usr/local/bin/radar

# Bundled styles and fonts, read by the api (BASEMAP_ROOT). Root-owned and
# world-readable, so the non-root user only reads them.
COPY rust/assets/basemap/styles/ /srv/basemap/styles/
COPY --from=glyphs /glyphs/ /srv/basemap/fonts/

ENV LISTEN_ADDR=0.0.0.0:8080 \
    BASEMAP_ROOT=/srv/basemap \
    LOG_LEVEL=info

LABEL io.radar-ng.replay-gate="rust-offline-replay" \
      org.opencontainers.image.source="https://github.com/mitchross/radar-ng"

USER 1000:1000
ENTRYPOINT ["/usr/local/bin/radar"]

# Temporal worker: the role comes from WORKER_ROLE (default legacy).
FROM runtime AS worker
EXPOSE 9464
CMD ["worker"]

# Open-Meteo API + sync worker, one artifact (the API pod overrides the command with
# /app/openmeteo-api serve ...). uid 999 is the upstream image's user.
FROM ${OPEN_METEO_IMAGE} AS open-meteo
LABEL org.opencontainers.image.licenses="MIT AND AGPL-3.0-only" \
      org.opencontainers.image.base.name="ghcr.io/open-meteo/open-meteo:1.6.0" \
      org.opencontainers.image.base.digest="sha256:e1517a01a061fd96e2a9017d022c5809bb51725bcd733bcbed435e7ea32dd9da" \
      org.opencontainers.image.title="radar-ng-open-meteo-worker" \
      org.opencontainers.image.description="Open-Meteo API with the radar-ng Temporal sync worker (Rust)" \
      org.opencontainers.image.source="https://github.com/mitchross/radar-ng" \
      io.radar-ng.replay-gate="rust-offline-replay"
COPY --from=busybox /out/busybox /usr/local/bin/busybox
COPY --from=radar /out/radar /usr/local/bin/radar
ENV OPENMETEO_BIN=/app/openmeteo-api \
    OPENMETEO_DATA_DIR=/app/data \
    OPENMETEO_PRUNE_DAYS=7 \
    LOG_LEVEL=info
USER 999:999
ENTRYPOINT ["/usr/local/bin/radar"]
CMD ["worker", "--role", "open-meteo"]

# API (tile-server). Last stage, so a build without --target gives the api.
FROM runtime AS api
# The web radar, served on every path the API and static lanes do not own (WEB_ROOT).
COPY --from=web /app/dist/ /srv/web/
# The page's CSP allows the Umami host the web build was made with; override at runtime if needed.
ARG VITE_UMAMI_HOST
ENV WEB_ROOT=/srv/web \
    WEB_ANALYTICS_ORIGIN=$VITE_UMAMI_HOST
EXPOSE 8080
CMD ["api"]
