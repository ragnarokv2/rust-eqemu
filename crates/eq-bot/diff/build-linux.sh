#!/bin/sh
# Builds the C++ programs compare_cpp / diff_cpp need on Linux, from system packages (Ubuntu 24.04):
#   apt-get install -y cmake ninja-build g++ ccache libboost-dev libcereal-dev rapidjson-dev libfmt-dev libglm-dev \
#     libmariadb-dev libuv1-dev librecast-dev libluajit-5.1-dev libsodium-dev libssl-dev zlib1g-dev uuid-dev
# usage: build-linux.sh <upstream source tree> <build dir>
# The test patches (diff/eqbot-*.patch) are applied to the source tree in place and reverted at the end.
set -eu
SRC=$1; OUT=$2; HERE=$(cd "$(dirname "$0")" && pwd)
# upstream's websocketpp submodule (the system 0.8.2 does not compile as C++20): fetch the pinned commit once
if [ ! -e "$SRC/submodules/websocketpp/websocketpp" ]; then
  WS=$(git -C "$SRC" ls-tree HEAD submodules/websocketpp | awk '{print $3}')
  git -C "$SRC/submodules/websocketpp" init -q
  git -C "$SRC/submodules/websocketpp" fetch -q --depth 1 https://github.com/zaphoyd/websocketpp.git "$WS"
  git -C "$SRC/submodules/websocketpp" checkout -q FETCH_HEAD
fi
for P in "$HERE"/eqbot-*.patch; do git -C "$SRC" apply "$P"; done
trap 'for P in "$HERE"/eqbot-*.patch; do git -C "$SRC" apply -R "$P"; done' EXIT
# Debian's cereal drops its bundled rapidjson: linux-shims/include points cereal/external/rapidjson at the system
# copy, and upstream (written for another compiler) lacks some standard includes that GCC 13 wants
cmake -S "$SRC" -B "$OUT" -G Ninja -DCMAKE_BUILD_TYPE=RelWithDebInfo -DCMAKE_TOOLCHAIN_FILE="$HERE/linux-shims/toolchain.cmake" -DCMAKE_CXX_FLAGS="-I$HERE/linux-shims/include -DCEREAL_RAPIDJSON_ASSERT=RAPIDJSON_ASSERT -include string -include cstdint -include cstring -include cstdlib -include algorithm" -DCMAKE_PREFIX_PATH="$HERE/linux-shims" \
  -DCMAKE_C_COMPILER_LAUNCHER=ccache -DCMAKE_CXX_COMPILER_LAUNCHER=ccache \
  -DEQEMU_BUILD_PERL=OFF -DEQEMU_BUILD_LUA=ON -DEQEMU_BUILD_LOGIN=ON -DEQEMU_BUILD_CLIENT_FILES=OFF \
  -DEQEMU_BUILD_PCH=ON -DEQEMU_BUILD_TESTS=OFF
cmake --build "$OUT" --target world zone loginserver shared_memory ucs -- -k 0
