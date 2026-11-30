#!/usr/bin/env bash
# Builds the zone NPC oracles (MSVC x64, Windows) from the UPSTREAM EQEmu sources and writes
# the test vectors in vectors/.
#
#   build.sh <EQEmu source root> <glm include dir> <fmt include dir> [build dir]
#
# <EQEmu source root>: a clone of github.com/EQEmu/EQEmu (the vectors were made from main 1d9cb5c).
# Whole files compiled: zone/spawngroup.cpp, zone/mob_movement_manager.cpp, zone/position.cpp.
# Functions extracted verbatim (awk, from the signature line to the closing brace) into the
# oracle translation units: entity.cpp (LimitCheckType, LimitCheckGroup, MakeNameUnique,
# RemoveNumbers), eqtime.cpp (IsInbetweenTime, IsTimeBefore, AddMinutes), waypoints.cpp
# (AI_SetRoambox, UpdateWaypoint, CalculateNewWaypoint, GetClosestWaypoint(s), SetWaypointPause,
# AssignWaypoints), spawn2.cpp (the Spawn2 timers, SpawnConditionChanged and the
# SpawnConditionManager), misc_functions.cpp (FloatToEQ*, FixHeading). Everything else the zone
# would provide comes from shim_*/.
set -euo pipefail
SRC=$(cd "$1" && pwd)
GLM=$(cd "$2" && pwd)
FMT=$(cd "$3" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
B=${4:-$HERE/../../../target/zone-npc-oracle}
mkdir -p "$B"
B=$(cd "$B" && pwd)
rm -rf "$B/src"
mkdir -p "$B/src/zone" "$B/src/common" "$B/obj"

# fn <file> <signature prefix>: the function starting at that line, to its closing brace
fn() { awk -v s="$2" 'index($0,s)==1{p=1} p{print} p&&/^}/{exit}' "$1"; }
need() { [ -s "$1" ] || { echo "extraction failed: $1"; exit 1; }; }

cp "$SRC/zone/spawngroup.cpp" "$SRC/zone/spawngroup.h" "$B/src/zone/"
{
	fn "$SRC/zone/entity.cpp" "bool EntityList::LimitCheckType"
	fn "$SRC/zone/entity.cpp" "bool EntityList::LimitCheckGroup"
	fn "$SRC/common/eqtime.cpp" "bool EQTime::IsInbetweenTime" |
		sed -e 's/EQTime::IsInbetweenTime/ShimTime::IsInbetweenTime/' -e 's/GetCurrentEQTimeOfDay(&tod);/tod.hour = (uint8)hour;/'
} >"$B/src/extract_sg.inc"
need "$B/src/extract_sg.inc"
[ "$(grep -c '^}' "$B/src/extract_sg.inc")" = 3 ] || { echo "extract_sg.inc: expected 3 functions"; exit 1; }

w() { cygpath -m "$1"; }
VCVARS="C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
FLAGS="/nologo /utf-8 /O2 /EHsc /std:c++20 /MD /W0 /DNDEBUG /DNOMINMAX /D_CRT_SECURE_NO_WARNINGS /DFMT_HEADER_ONLY /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL"
inc() { echo "/I\"$(w "$HERE/$1")\" /I\"$(w "$B/src")\" /I\"$(w "$SRC")\" /I\"$(w "$GLM")\" /I\"$(w "$FMT")\""; }
{
	echo "@echo off"
	echo "call \"$VCVARS\" >nul || exit /b 1"
	echo "cl $FLAGS $(inc shim_sg) /Fo\"$(w "$B/obj")/\" /Fe\"$(w "$B/oracle_sg.exe")\" \"$(w "$HERE/oracle_sg.cpp")\" || exit /b 1"
} >"$B/build.bat"
cmd //c "$(w "$B/build.bat")"
mkdir -p "$HERE/vectors"
"$B/oracle_sg.exe" >"$HERE/vectors/spawngroup.txt"
wc -l "$HERE/vectors/"*.txt
