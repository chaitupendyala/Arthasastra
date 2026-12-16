# Builds natively on the Raspberry Pi (arm64). First build takes ~10-15 min
# on a Pi 5 because SQLCipher and OpenSSL are compiled from source.
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
COPY templates ./templates
COPY static ./static
RUN cargo build --release --locked && strip target/release/arthasastr

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tzdata curl tesseract-ocr tesseract-ocr-eng poppler-utils \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home /data artha \
 && mkdir -p /data /backups && chown artha /data /backups
COPY --from=build /src/target/release/arthasastr /usr/local/bin/arthasastr
USER artha
ENV ARTHA_BIND=0.0.0.0:8080 ARTHA_DB_PATH=/data/arthasastr.db ARTHA_BACKUP_DIR=/backups
EXPOSE 8080
HEALTHCHECK --interval=60s --timeout=5s CMD curl -fsS http://127.0.0.1:8080/health || exit 1
ENTRYPOINT ["arthasastr"]
