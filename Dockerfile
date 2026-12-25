# The Rust EQEmu server programs on Linux. Build: docker build -t rust-eqemu .
# Run one program per container with the server folder (eqemu_config.json, maps, quests, ...) mounted at /server:
#   docker run --rm -v /path/to/server:/server rust-eqemu rust-world
# Programs: rust-server (the whole server in one process: docker run ... rust-eqemu rust-server /server), rust-world, rust-zone,
# rust-login, rust-queryserv, rust-ucs (rust-ucs --config /server/eqemu_config.json), eqlaunch, shared_memory.
# The launcher starts zones from `server.launcher.exe` in eqemu_config.json: set it to /usr/local/bin/rust-zone.
# Pin the bases by digest for a release build: docker build --build-arg RUST_IMAGE=rust:1-bookworm@sha256:... --build-arg RUNTIME_IMAGE=debian:bookworm-slim@sha256:...
# the compiler is the one rust-toolchain.toml pins: rustup in the image fetches it
ARG RUST_IMAGE=rust:1-bookworm
ARG RUNTIME_IMAGE=debian:bookworm-slim
FROM ${RUST_IMAGE} AS build
# the vendored LuaJIT (mlua) needs a C compiler and make
RUN apt-get update && apt-get install -y --no-install-recommends build-essential && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --locked \
    -p rust-server -p rust-world -p rust-zone -p rust-login -p rust-queryserv -p rust-ucs -p eqemu-tools

FROM ${RUNTIME_IMAGE}
# tini is PID 1: the kernel delivers no signal to a PID 1 without a handler, and it reaps the zone processes
# eqlaunch starts; the servers catch SIGTERM themselves (flush and save, as upstream's CatchSignal)
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home eqemu
COPY --from=build /src/target/release/rust-server /src/target/release/rust-world /src/target/release/rust-zone /src/target/release/rust-login \
     /src/target/release/rust-queryserv /src/target/release/rust-ucs /src/target/release/eqlaunch \
     /src/target/release/shared_memory /usr/local/bin/
WORKDIR /server
VOLUME /server
# not root: the mounted server folder (eqemu_config.json holds the database password) must be readable by
# uid 10001 and writable for logs/ and shared/; override with `docker run --user`
USER eqemu
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["rust-world", "/server"]
