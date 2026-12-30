# syntax=docker/dockerfile:1
# DO Chat (Podman->k3s, ADR-0009): the conveyor clones only Chat.Rust, so the sibling DigiTFactory.Rust.Libraries
# are fetched here at the pinned revision (same as DTF_REVISION in CI).
ARG DTF_LIBS_REPO=https://github.com/Ekstrem/DigiTFactory.Rust.Libraries.git
ARG DTF_LIBS_REV=53c806b236cda8874f72b644e75410f6c986dc13
FROM rust:bookworm AS build
ARG DTF_LIBS_REPO DTF_LIBS_REV
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /src
RUN git clone --filter=blob:none "${DTF_LIBS_REPO}" /DigiTFactory.Rust.Libraries \
    && git -C /DigiTFactory.Rust.Libraries checkout -q "${DTF_LIBS_REV}"
COPY . .
RUN cargo build --release --locked -p messages-api

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home chat
COPY --from=build /src/target/release/messages-api /usr/local/bin/messages-api
USER chat
ENV CHAT_LISTEN_ADDR=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=2s --retries=3 \
    CMD curl --fail --silent http://127.0.0.1:8080/hc || exit 1
ENTRYPOINT ["messages-api"]
