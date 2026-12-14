# syntax=docker/dockerfile:1

# Same compiler as CI (.github/workflows/ci.yml). Raise both together.
ARG RUST_VERSION=1.99.1

FROM rust:${RUST_VERSION}-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# The cache mounts keep the crate registry and the target directory between builds.
# The binary is copied out of the cache, because a cache mount is not part of the image.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    CARGO_PROFILE_RELEASE_STRIP=true cargo build --release --locked -p rustr \
 && cp target/release/rustr /rustr

# Same Debian release as the build stage, so the glibc matches.
FROM debian:bookworm-slim
# rustr spawns the system git. Debian 12 ships git 2.39, rustr needs 2.32 or later.
RUN apt-get update \
 && apt-get install -y --no-install-recommends git \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home-dir /data --no-create-home rustr \
 && mkdir /data \
 && chown rustr:rustr /data
COPY --from=build /rustr /usr/local/bin/rustr

# One user for the server and the CLI (`docker exec`): git refuses repositories owned by another user.
USER rustr
ENV RUSTR_DATA_DIR=/data
VOLUME /data
EXPOSE 8080

# rustr stops gracefully on SIGINT only. As PID 1 the container would ignore SIGTERM
# and `docker stop` would wait 10 s, then kill the server.
STOPSIGNAL SIGINT

# Inside a container the server must listen on 0.0.0.0 to be reachable. rustr has no
# authentication and the Host check is off on 0.0.0.0: publish the port on localhost only
# (-p 127.0.0.1:8080:8080) or put an authenticating reverse proxy in front.
ENTRYPOINT ["rustr"]
CMD ["serve", "--listen", "0.0.0.0:8080"]
