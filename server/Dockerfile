# Open Notes sync server: a static musl binary in an empty image.
# Build from the repository root (the server is part of the Cargo workspace):
#   docker build -f server/Dockerfile -t open-notes-server .
# Multi-arch: docker buildx build --platform linux/amd64,linux/arm64 -f server/Dockerfile .

FROM rust:1-alpine AS build
RUN apk add --no-cache build-base
WORKDIR /src
# The build context has no .git: the version (scripts/version.sh) comes in as a build argument,
# e.g. --build-arg OPENNOTES_VERSION=v20261101-adecb1a (server/package.sh sets it).
ARG OPENNOTES_VERSION=unknown
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p opennotes-server \
    && cp target/release/opennotes-server /opennotes-server
# The data directory, owned by the unprivileged user the server runs as.
RUN mkdir -p /data && chown 10001:10001 /data

FROM scratch
COPY --from=build /opennotes-server /opennotes-server
COPY --from=build --chown=10001:10001 /data /data
ENV OPENNOTES_DATA_DIR=/data \
    OPENNOTES_LISTEN=0.0.0.0:8080
USER 10001:10001
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s CMD ["/opennotes-server", "healthcheck"]
ENTRYPOINT ["/opennotes-server"]
CMD ["serve"]
