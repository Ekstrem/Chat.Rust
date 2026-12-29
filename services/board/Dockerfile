# syntax=docker/dockerfile:1
FROM rust:1.100-bookworm AS build
WORKDIR /workspace/services/board
COPY services/board/Cargo.toml services/board/Cargo.lock ./
COPY services/board/crates ./crates
RUN cargo build --release --locked -p board-api

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install --yes --no-install-recommends git ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 65532 --create-home nonroot
ARG CHAT_RUST_REVISION=unknown
ARG DTF_REVISION=unknown
LABEL org.opencontainers.image.title="Chat Board" \
      org.opencontainers.image.revision="${CHAT_RUST_REVISION}" \
      io.digitfactory.libraries.revision="${DTF_REVISION}"
COPY --from=build /workspace/services/board/target/release/board-api /usr/local/bin/board-api
ENV PORT=8080 \
    HOME=/home/nonroot \
    GIT_CONFIG_COUNT=1 \
    GIT_CONFIG_KEY_0=safe.directory \
    GIT_CONFIG_VALUE_0=*
EXPOSE 8080
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/board-api"]
