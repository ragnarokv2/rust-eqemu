# The Rust EQEmu server programs on Linux. Build: docker build -t rust-eqemu .
# Run one program per container with the server folder (eqemu_config.json, maps, quests, ...) mounted at /server:
#   docker run --rm -v /path/to/server:/server rust-eqemu rust-world
# Programs: rust-world, rust-zone, rust-login, rust-queryserv, rust-ucs (rust-ucs --config /server/eqemu_config.json), eqlaunch, shared_memory.
# The launcher starts zones from `server.launcher.exe` in eqemu_config.json: set it to /usr/local/bin/rust-zone.
FROM rust:1-bookworm AS build
# the vendored LuaJIT (mlua) needs a C compiler and make
RUN apt-get update && apt-get install -y --no-install-recommends build-essential && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --locked \
    -p rust-world -p rust-zone -p rust-login -p rust-queryserv -p rust-ucs -p eqemu-tools

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/rust-world /src/target/release/rust-zone /src/target/release/rust-login \
     /src/target/release/rust-queryserv /src/target/release/rust-ucs /src/target/release/eqlaunch \
     /src/target/release/shared_memory /usr/local/bin/
WORKDIR /server
VOLUME /server
CMD ["rust-world", "/server"]
