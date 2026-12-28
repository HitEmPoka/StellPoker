# rust:1.93.0
FROM rust@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY contracts/ ./contracts/
COPY circuits/ ./circuits/
COPY scripts/ ./scripts/
COPY stellar-zk-cards/ ./stellar-zk-cards/
COPY services/ ./services/
COPY vendor/ ./vendor/
RUN ./scripts/compile-circuits.sh
RUN cargo build --release --locked -p mpc-node

# Build co-noir from source
# rust:1.93.0
FROM rust@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS conoir-builder
RUN cargo install --git https://github.com/TaceoLabs/co-snarks --branch main co-noir

# debian:bookworm-slim
FROM debian@sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c
RUN apt-get update && apt-get install -y ca-certificates curl && rm -rf /var/lib/apt/lists/* && \
    groupadd -r -g 1000 stellpoker && \
    useradd -r -u 1000 -g stellpoker -d /app -s /sbin/nologin stellpoker
COPY --from=builder /app/target/release/mpc-node /usr/local/bin/mpc-node
COPY --from=conoir-builder /usr/local/cargo/bin/co-noir /usr/local/bin/co-noir
COPY --from=builder /app/circuits /app/circuits
RUN mkdir -p /app/crs /app/config && chown -R 1000:1000 /app

# Party configs and CRS are mounted via docker-compose volumes

USER stellpoker

CMD ["mpc-node"]
