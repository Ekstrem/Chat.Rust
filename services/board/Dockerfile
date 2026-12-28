# syntax=docker/dockerfile:1
# Chat Board (Rust) — самодостаточная сборка (dtf-libs не нужны: у board нет path-зависимостей от DTF libs).
# Контекст — корень workspace.
ARG RUST_IMAGE=rust:1.100-bookworm

FROM ${RUST_IMAGE} AS build
WORKDIR /workspace
COPY services/board/Cargo.toml services/board/Cargo.lock ./
COPY services/board/crates ./crates
RUN cargo build --release --locked -p board-api

FROM debian:bookworm-slim
ARG CHAT_RUST_REVISION=unknown
ARG DTF_REVISION=unknown
LABEL org.opencontainers.image.revision="${CHAT_RUST_REVISION}" \
      org.opencontainers.image.source="https://github.com/Ekstrem/Chat.Rust" \
      exinfra.dtf.revision="${DTF_REVISION}"
COPY --from=build /workspace/services/board/target/release/board-api /usr/local/bin/board-api
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/board-api"]
