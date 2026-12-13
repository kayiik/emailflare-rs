# Build the dashboard and the binary, then keep only the runtime pieces.
#
#   docker build -t emailflare .
#   docker run -d -p 8788:8788 -v emailflare-data:/data \
#     -e SESSION_SECRET="$(openssl rand -hex 32)" emailflare

FROM node:22-bookworm-slim AS ui
WORKDIR /build/ui
COPY ui/package.json ui/package-lock.json ./
RUN npm ci
COPY ui/ ./
COPY docs/API.md /build/docs/API.md
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY migrations ./migrations
COPY --from=ui /build/ui/dist ./ui/dist
RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 emailflare \
    && useradd --system --uid 10001 --gid emailflare \
        --home-dir /data --shell /usr/sbin/nologin emailflare \
    && install -d -o emailflare -g emailflare /data

COPY --from=build /build/target/release/emailflare /usr/local/bin/emailflare

USER emailflare
WORKDIR /data

ENV BIND=0.0.0.0:8788 \
    DATA_DIR=/data \
    DATABASE_URL="sqlite:///data/emailflare.db?mode=rwc" \
    PUBLIC_URL="http://localhost:8788"

VOLUME ["/data"]
EXPOSE 8788

HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8788/health || exit 1

ENTRYPOINT ["/usr/local/bin/emailflare"]
