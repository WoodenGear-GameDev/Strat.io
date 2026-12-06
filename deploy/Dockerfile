# Многоэтапная сборка для Stratio:
# - meta:  бинарник Control Plane (stratio-meta)
# - game:  бинарник Data Plane (stratio-game)
# - proxy: статика клиента (WASM + Vite) поверх Nginx

# 1. Базовый образ Rust с установленным wasm32-unknown-unknown и wasm-pack
FROM rust:1-bookworm AS rust-base

WORKDIR /app

# Фиксируем тулчейн из rust-toolchain.toml и ставим wasm-pack для сборки клиента
COPY rust-toolchain.toml ./
RUN rustup show active-toolchain \
    && cargo install --locked wasm-pack

# 2. Сборка Rust-серверов (meta и game)
FROM rust-base AS rust-builder

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release -p stratio-meta -p stratio-game

# 3. Runtime-образ для stratio-meta
FROM debian:bookworm-slim AS meta

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=rust-builder /app/target/release/stratio-meta /usr/local/bin/stratio-meta

# Каталог для постоянного volume SQLite (WAL-файлы .db, .db-wal, .db-shm)
RUN mkdir -p /data

EXPOSE 8080
CMD ["stratio-meta"]

# 4. Runtime-образ для stratio-game
FROM debian:bookworm-slim AS game

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=rust-builder /app/target/release/stratio-game /usr/local/bin/stratio-game

EXPOSE 8080
CMD ["stratio-game"]

# 5. Сборка WASM-клиента и статики Vite
FROM rust-base AS client-builder

# Устанавливаем Node.js 22 и pnpm для сборки client/dist
RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/* \
    && corepack enable \
    && corepack prepare pnpm@latest --activate

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY client ./client

RUN wasm-pack build crates/stratio-wasm --release --target web --out-dir ../../client/src/wasm \
    && pnpm --dir client install --frozen-lockfile \
    && pnpm --dir client build

# 6. Финальный образ обратного прокси (Nginx + статика client/dist)
FROM nginx:1.27-alpine AS proxy

COPY deploy/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=client-builder /app/client/dist /usr/share/nginx/html

EXPOSE 80
