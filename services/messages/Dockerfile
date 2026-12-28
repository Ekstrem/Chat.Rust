# syntax=docker/dockerfile:1
# Chat Messages (Rust) — самодостаточная сборка для конвейера ExInfra (ADR-0009): конвейер клонирует ТОЛЬКО этот
# репозиторий, поэтому DigiTFactory.Rust.Libraries (path-зависимости в Cargo.toml) подтягиваются здесь по
# фиксированной ревизии — той же, что пиннит CI (DTF_REVISION в .github/workflows/*.yml).
# Контекст сборки — корень workspace (см. services/messages/exinfra.yaml: build.context = "..").
ARG DTF_LIBS_REPO=https://github.com/Ekstrem/DigiTFactory.Rust.Libraries.git
ARG DTF_LIBS_REV=53c806b236cda8874f72b644e75410f6c986dc13
ARG RUST_IMAGE=rust:1.100-bookworm

FROM ${RUST_IMAGE} AS build
ARG DTF_LIBS_REPO DTF_LIBS_REV
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /src
# Соседний checkout, как ожидает Cargo.toml (../DigiTFactory.Rust.Libraries)
RUN git clone --filter=blob:none "${DTF_LIBS_REPO}" /DigiTFactory.Rust.Libraries \
    && git -C /DigiTFactory.Rust.Libraries checkout -q "${DTF_LIBS_REV}"
COPY . .
RUN cargo build --release --locked -p chat-api

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home chat
ARG CHAT_RUST_REVISION=unknown
ARG DTF_REVISION=${DTF_LIBS_REV}
LABEL org.opencontainers.image.revision="${CHAT_RUST_REVISION}" \
      org.opencontainers.image.source="https://github.com/Ekstrem/Chat.Rust" \
      exinfra.dtf.revision="${DTF_REVISION}"
COPY --from=build /src/target/release/chat-api /usr/local/bin/chat-api
USER chat
ENV CHAT_LISTEN_ADDR=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=2s --retries=3 \
    CMD curl --fail --silent http://127.0.0.1:8080/hc || exit 1
ENTRYPOINT ["chat-api"]
