# syntax=docker/dockerfile:1
# DO Chat (Podman->k3s, ADR-0009): the conveyor clones only Chat.Rust, so the sibling DigiTFactory.Rust.Libraries
# are fetched here at the pinned revision (same as DTF_REVISION in CI).
ARG DTF_LIBS_REPO=https://github.com/Ekstrem/DigiTFactory.Rust.Libraries.git
ARG DTF_LIBS_REV=53c806b236cda8874f72b644e75410f6c986dc13
FROM rust:1.100-bookworm AS build
ARG DTF_LIBS_REPO DTF_LIBS_REV
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /workspace/services/agents
RUN git clone --filter=blob:none "${DTF_LIBS_REPO}" /DigiTFactory.Rust.Libraries \
    && git -C /DigiTFactory.Rust.Libraries checkout -q "${DTF_LIBS_REV}"
COPY services/agents/Cargo.toml services/agents/Cargo.lock ./
COPY services/agents/crates ./crates
RUN cargo build --release --locked -p agents-api

FROM gcr.io/distroless/cc-debian12:nonroot
ARG CHAT_RUST_REVISION=unknown
ARG DTF_REVISION=unknown
LABEL org.opencontainers.image.title="Chat Agents" \
      org.opencontainers.image.revision="${CHAT_RUST_REVISION}" \
      io.digitfactory.libraries.revision="${DTF_REVISION}"
COPY --from=build /workspace/services/agents/target/release/agents-api /usr/local/bin/agents-api
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
ENV PORT=8080
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/usr/local/bin/agents-api"]
