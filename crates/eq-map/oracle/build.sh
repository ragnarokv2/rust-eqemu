#!/usr/bin/env bash
# Builds the eq-map oracle (MSVC x64, Windows) from upstream EQEmu sources and regenerates
# the test vectors in ../tests/vectors.
#
#   build.sh <EQEmu source root> <deps dir> <maps dir> [build dir]
#
# <EQEmu source root>: an upstream EQEmu tree (github.com/EQEmu/EQEmu; ported from 1d9cb5c).
# <deps dir>: the libraries upstream takes from vcpkg, at the versions its vcpkg baseline pins,
# as checkouts named recastnavigation/ (v1.6.0), glm/ (1.0.2), fmt/ (12.1.0) and zlib/ (v1.3.1):
#   git clone --depth 1 --branch v1.6.0 https://github.com/recastnavigation/recastnavigation.git
#   git clone --depth 1 --branch 1.0.2 https://github.com/g-truc/glm.git
#   git clone --depth 1 --branch 12.1.0 https://github.com/fmtlib/fmt.git
#   git clone --depth 1 --branch v1.3.1 https://github.com/madler/zlib.git
# Only zone/{map,raycast_mesh,water_map*,oriented_bounding_box,pathfinder_*,position}.*,
# common/{types,data_verification,compression}.*, common/memory/ksm.*, zlib, glm, fmt and
# Detour are compiled; everything else the zone server would provide comes from shim/.
#
# One patch is applied to the copied pathfinder_nav_mesh.cpp: FindPath declares its straight-path
# arrays with 256 entries but tells findStraightPath it has room for 2048, so a long path writes
# past the stack arrays (undefined behaviour). The oracle sizes them 2048, like the Rust port.
set -euo pipefail
SRC=$(cd "$1" && pwd)
DEPS=$(cd "$2" && pwd)
MAPS=$(cd "$3" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
B=${4:-$HERE/../../../target/eq-map-oracle}
mkdir -p "$B"
B=$(cd "$B" && pwd)
rm -rf "$B/src"
mkdir -p "$B/src/zone" "$B/src/common/memory" "$B/src/recastnavigation" "$B/obj" "$B/out"

for f in map raycast_mesh water_map water_map_v1 water_map_v2 oriented_bounding_box pathfinder_interface \
	pathfinder_nav_mesh pathfinder_null position; do
	cp "$SRC/zone/$f.cpp" "$SRC/zone/$f.h" "$B/src/zone/"
done
cp "$SRC/common/types.h" "$SRC/common/data_verification.h" "$SRC/common/compression.h" \
	"$SRC/common/compression.cpp" "$B/src/common/"
cp "$SRC/common/memory/ksm.h" "$SRC/common/memory/ksm.cpp" "$B/src/common/memory/"
# the sources include "recastnavigation/Detour*.h", the vcpkg install layout
cp "$DEPS"/recastnavigation/Detour/Include/*.h "$B/src/recastnavigation/"
cp -r "$HERE/shim/." "$B/src/"
sed -i -e 's/glm::vec3 straight_path\[max_polys\];/glm::vec3 straight_path[2048];/' \
	-e 's/unsigned char straight_path_flags\[max_polys\];/unsigned char straight_path_flags[2048];/' \
	-e 's/dtPolyRef straight_path_polys\[max_polys\];/dtPolyRef straight_path_polys[2048];/' \
	"$B/src/zone/pathfinder_nav_mesh.cpp"
[ "$(grep -c '\[2048\];' "$B/src/zone/pathfinder_nav_mesh.cpp")" -ge 3 ] || { echo "FindPath patch did not apply"; exit 1; }

# a reused build dir must hold zlib 1.3.1 (the version recorded next to its build)
if ! ls "$B"/zlib/Release/zlib*.lib >/dev/null 2>&1 || ! grep -q '^#define ZLIB_VERSION "1.3.1"' "$DEPS/zlib/zlib.h" 	|| [ "$(cat "$B/zlib/.version" 2>/dev/null)" != "1.3.1" ]; then
	grep -q '^#define ZLIB_VERSION "1.3.1"' "$DEPS/zlib/zlib.h" || { echo "zlib checkout is not v1.3.1"; exit 1; }
	rm -rf "$B/zlib"
	cmake -G "Visual Studio 17 2022" -A x64 -S "$DEPS/zlib" -B "$B/zlib" >/dev/null
	cmake --build "$B/zlib" --config Release --target zlibstatic >/dev/null
	echo 1.3.1 >"$B/zlib/.version"
fi
ZLIB=$(ls "$B"/zlib/Release/zlib*.lib | head -1)

w() { cygpath -m "$1"; }
VCVARS="C:\\Program Files\\Microsoft Visual Studio\\2022\\Community\\VC\\Auxiliary\\Build\\vcvars64.bat"
FLAGS="/nologo /c /O2 /EHsc /std:c++20 /utf-8 /MD /W0 /DNDEBUG /DNOMINMAX /D_CRT_SECURE_NO_WARNINGS /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL"
INC="/I\"$(w "$B/src")\" /I\"$(w "$B/zlib")\" /I\"$(w "$DEPS/zlib")\" /I\"$(w "$DEPS/glm")\" /I\"$(w "$DEPS/fmt/include")\" /I\"$(w "$DEPS/recastnavigation/Detour/Include")\""
OBJ=$(w "$B/obj")/
{
	echo "@echo off"
	echo "call \"$VCVARS\" >nul || exit /b 1"
	echo "cl $FLAGS $INC /Fo\"$OBJ\" /DcreateRaycastMesh=createRaycastMesh_real \"$(w "$B/src/zone/raycast_mesh.cpp")\" || exit /b 1"
	SRCS=""
	for f in map water_map water_map_v1 water_map_v2 oriented_bounding_box pathfinder_interface pathfinder_nav_mesh \
		pathfinder_null position; do SRCS="$SRCS \"$(w "$B/src/zone/$f.cpp")\""; done
	SRCS="$SRCS \"$(w "$B/src/common/compression.cpp")\" \"$(w "$B/src/common/memory/ksm.cpp")\" \"$(w "$HERE/oracle.cpp")\""
	for f in DetourCommon DetourNavMesh DetourNavMeshQuery DetourNode DetourAlloc DetourAssert; do
		SRCS="$SRCS \"$(w "$DEPS/recastnavigation/Detour/Source/$f.cpp")\""
	done
	echo "cl $FLAGS $INC /Fo\"$OBJ\" $SRCS || exit /b 1"
	echo "link /nologo /OUT:\"$(w "$B/oracle.exe")\" \"$OBJ*.obj\" \"$(w "$ZLIB")\" || exit /b 1"
} >"$B/build.bat"
cmd //c "$(w "$B/build.bat")"

ZONES="sky warrens2 frogequip vequip firiona_lit qeynos2 halas akanon cabeast felwithea poknowledge commons nro
lavastorm gfaydark befallen blackburrow crushbone cazicthule soldungb unrest kedge cauldron lakerathe timorous oot
cobaltscar anguish arena bazaar buriedsea tutorialb lavastorm@legacy"
(cd "$B/out" && "$B/oracle.exe" "$(cygpath -m "$MAPS")" "$(cygpath -m "$B/out")" $ZONES)
VEC="$HERE/../tests/vectors"
mkdir -p "$VEC"
for f in "$B"/out/*.txt; do gzip -9 -n -c "$f" >"$VEC/$(basename "$f").gz"; done
ls -l "$VEC"
