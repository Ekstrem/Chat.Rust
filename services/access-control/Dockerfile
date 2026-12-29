# syntax=docker/dockerfile:1
FROM rust:1.100-bookworm AS build
WORKDIR /workspace/services/access-control
# access-control-tests link the real Messages crates for legacy parity.
# Cargo loads those manifests even for an access-control-api-only release build.
COPY Cargo.toml Cargo.lock /workspace/
COPY crates /workspace/crates
COPY services/access-control/Cargo.toml services/access-control/Cargo.lock ./
COPY services/access-control/crates ./crates
COPY --from=dtf-libs . /DigiTFactory.Rust.Libraries
RUN cargo build --release --locked -p access-control-api

FROM gcr.io/distroless/cc-debian12:nonroot
ARG CHAT_RUST_REVISION=unknown
ARG DTF_REVISION=unknown
LABEL org.opencontainers.image.title="Chat AccessControl" \
      org.opencontainers.image.revision="${CHAT_RUST_REVISION}" \
      io.digitfactory.libraries.revision="${DTF_REVISION}"
COPY --from=build /workspace/services/access-control/target/release/access-control-api /usr/local/bin/access-control-api
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
ENV PORT=8080
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/usr/local/bin/access-control-api"]
