# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY deploy ./deploy
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home /data --shell /usr/sbin/nologin media-svc \
    && mkdir -p /data \
    && chown media-svc:media-svc /data
COPY --from=build /src/target/release/media-svc /usr/local/bin/media-svc
COPY config.toml /etc/media-svc/config.toml
USER media-svc
ENV MEDIA_SVC_DATA_DIR=/data
EXPOSE 8080
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/bin/media-svc"]
CMD ["--config", "/etc/media-svc/config.toml"]
