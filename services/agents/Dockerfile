# syntax=docker/dockerfile:1
# Chat Agents (Rust) — самодостаточная сборка для конвейера ExInfra: dtf-libs по pinned SHA. Контекст — корень workspace.
ARG DTF_LIBS_REPO=https://github.com/Ekstrem/DigiTFactory.Rust.Libraries.git
ARG DTF_LIBS_REV=53c806b236cda8874f72b644e75410f6c986dc13
ARG RUST_IMAGE=rust:1.100-bookworm

FROM ${RUST_IMAGE} AS build
ARG DTF_LIBS_REPO DTF_LIBS_REV
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /workspace
COPY services/agents/Cargo.toml services/agents/Cargo.lock ./
COPY services/agents/crates ./crates
RUN git clone --filter=blob:none "${DTF_LIBS_REPO}" /DigiTFactory.Rust.Libraries \
    && git -C /DigiTFactory.Rust.Libraries checkout -q "${DTF_LIBS_REV}"
RUN cargo build --release --locked -p agents-api

FROM gcr.io/distroless/cc-debian12:nonroot
ARG CHAT_RUST_REVISION=unknown
ARG DTF_REVISION=${DTF_LIBS_REV}
LABEL org.opencontainers.image.revision="${CHAT_RUST_REVISION}" \
      org.opencontainers.image.source="https://github.com/Ekstrem/Chat.Rust" \
      exinfra.dtf.revision="${DTF_REVISION}"
COPY --from=build /workspace/services/agents/target/release/agents-api /usr/local/bin/agents-api
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/agents-api"]
