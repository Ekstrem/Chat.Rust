# syntax=docker/dockerfile:1
FROM rust:1.100-bookworm AS build
WORKDIR /workspace/services/agents
COPY services/agents/Cargo.toml services/agents/Cargo.lock ./
COPY services/agents/crates ./crates
COPY --from=dtf-libs . /DigiTFactory.Rust.Libraries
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
