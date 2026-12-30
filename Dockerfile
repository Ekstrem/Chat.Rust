# syntax=docker/dockerfile:1
# Supply the sibling checkout as a named build context:
# docker build --build-context dtf-libs=../DigiTFactory.Rust.Libraries .
FROM rust:bookworm AS build
WORKDIR /src
COPY --from=dtf-libs /Cargo.toml /DigiTFactory.Rust.Libraries/Cargo.toml
COPY --from=dtf-libs /crates/ /DigiTFactory.Rust.Libraries/crates/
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
