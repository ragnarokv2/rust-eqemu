#!/usr/bin/env bash
# Builds the eq-map oracle (MSVC x64, Windows) from the PUBLIC EQEmu sources and regenerates
# the test vectors in ../tests/vectors.
#
#   build.sh <EQEmu source root> <maps dir> [build dir]
#
# <EQEmu source root>: a tree laid out like Release-NMS-Server (zone/, common/, libs/zlibng,
# submodules/{glm,fmt,recastnavigation}), e.g. exported with
#   git -C NMS-Release archive origin/main Release-NMS-Server | tar -x
# Only zone/{map,raycast_mesh,water_map*,oriented_bounding_box,pathfinder_*,position}.*,
# common/{types,data_verification,compression}.*, common/memory/ksm.hpp, zlib-ng, glm, fmt and
# Detour are compiled; everything else the zone server would provide comes from shim/.
#
# One patch is applied to the copied pathfinder_nav_mesh.cpp: FindPath declares its straight-path
# arrays with 256 entries but tells findStraightPath it has room for 2048, so a long path writes
# past the stack arrays (undefined behaviour). The oracle sizes them 2048, like the Rust port.
set -euo pipefail
SRC=$(cd "$1" && pwd)
MAPS=$(cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
B=${3:-$HERE/../../../target/eq-map-oracle}
mkdir -p "$B"
B=$(cd "$B" && pwd)
rm -rf "$B/src"
mkdir -p "$B/src/zone" "$B/src/common/memory" "$B/obj" "$B/out"

for f in map raycast_mesh water_map water_map_v1 water_map_v2 oriented_bounding_box pathfinder_interface \
	pathfinder_nav_mesh pathfinder_null position; do
	cp "$SRC/zone/$f.cpp" "$SRC/zone/$f.h" "$B/src/zone/"
done
cp "$SRC/common/types.h" "$SRC/common/data_verification.h" "$SRC/common/compression.h" \
	"$SRC/common/compression.cpp" "$B/src/common/"
cp "$SRC/common/memory/ksm.hpp" "$B/src/common/memory/"
cp -r "$HERE/shim/." "$B/src/"
sed -i -e 's/glm::vec3 straight_path\[max_polys\];/glm::vec3 straight_path[2048];/' \
	-e 's/unsigned char straight_path_flags\[max_polys\];/unsigned char straight_path_flags[2048];/' \
	-e 's/dtPolyRef straight_path_polys\[max_polys\];/dtPolyRef straight_path_polys[2048];/' \
	"$B/src/zone/pathfinder_nav_mesh.cpp"
[ "$(grep -c '\[2048\];' "$B/src/zone/pathfinder_nav_mesh.cpp")" -ge 3 ] || { echo "FindPath patch did not apply"; exit 1; }

if ! ls "$B"/zlib/Release/zlib*.lib >/dev/null 2>&1; then
	rm -rf "$B/zlib"
	cmake -G "Visual Studio 17 2022" -A x64 -S "$SRC/libs/zlibng" -B "$B/zlib" -DZLIB_COMPAT=ON \
		-DZLIB_ENABLE_TESTS=OFF >/dev/null
	cmake --build "$B/zlib" --config Release --target zlibstatic >/dev/null
fi
ZLIB=$(ls "$B"/zlib/Release/zlib*.lib | head -1)

w() { cygpath -m "$1"; }
VCVARS="C:\\Program Files\\Microsoft Visual Studio\\2022\\Community\\VC\\Auxiliary\\Build\\vcvars64.bat"
FLAGS="/nologo /c /O2 /EHsc /std:c++20 /MD /W0 /DNDEBUG /DNOMINMAX /D_CRT_SECURE_NO_WARNINGS /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL /DZLIB_COMPAT"
INC="/I\"$(w "$B/src")\" /I\"$(w "$B/zlib")\" /I\"$(w "$SRC/libs/zlibng")\" /I\"$(w "$SRC/submodules/glm")\" /I\"$(w "$SRC/submodules/fmt/include")\" /I\"$(w "$SRC/submodules/recastnavigation/Detour/Include")\""
OBJ=$(w "$B/obj")/
{
	echo "@echo off"
	echo "call \"$VCVARS\" >nul || exit /b 1"
	echo "cl $FLAGS $INC /Fo\"$OBJ\" /DcreateRaycastMesh=createRaycastMesh_real \"$(w "$B/src/zone/raycast_mesh.cpp")\" || exit /b 1"
	SRCS=""
	for f in map water_map water_map_v1 water_map_v2 oriented_bounding_box pathfinder_interface pathfinder_nav_mesh \
		pathfinder_null position; do SRCS="$SRCS \"$(w "$B/src/zone/$f.cpp")\""; done
	SRCS="$SRCS \"$(w "$B/src/common/compression.cpp")\" \"$(w "$HERE/oracle.cpp")\""
	for f in DetourCommon DetourNavMesh DetourNavMeshQuery DetourNode DetourAlloc DetourAssert; do
		SRCS="$SRCS \"$(w "$SRC/submodules/recastnavigation/Detour/Source/$f.cpp")\""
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
