# Image of shmupx-cast (match broadcast relay) for Cloud Run. No credentials inside: Cloud Storage and
# Firestore are reached with the service's own account through the metadata server.
FROM rust:1-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /app/target/release/shmupx-cast /usr/local/bin/shmupx-cast
RUN useradd --system --uid 10001 --no-create-home shmupx
USER shmupx
ENV PORT=8080
EXPOSE 8080
CMD ["shmupx-cast"]
