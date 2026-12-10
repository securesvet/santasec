FROM node:24-bookworm-slim AS frontend
WORKDIR /build
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY vite.config.js ./
COPY frontend/ frontend/
COPY public/ public/
RUN npm run build

FROM rust:1.99.1-bookworm AS build
WORKDIR /build
ARG CARGO_BUILD_JOBS=2

COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN cargo build --locked --release --jobs "$CARGO_BUILD_JOBS"

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && install -d -o 10001 -g 10001 /app /data

WORKDIR /app
COPY --from=build /build/target/release/santasec /usr/local/bin/santasec
COPY --from=frontend --chown=10001:10001 /build/public/ public/

ENV BIND_ADDR=0.0.0.0:8080 \
    PUBLIC_URL=https://santasec.ru/ \
    DATABASE_PATH=/data/santasec.sqlite3 \
    PUBLIC_DIR=/app/public
EXPOSE 8080
USER 10001:10001
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["curl", "--fail", "--silent", "--show-error", "http://127.0.0.1:8080/healthz"]
STOPSIGNAL SIGINT
ENTRYPOINT ["/usr/local/bin/santasec"]
