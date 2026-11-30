#!/usr/bin/env bash
# Builds the zone NPC oracles (MSVC x64, Windows) from the UPSTREAM EQEmu sources and writes
# the test vectors in vectors/.
#
#   build.sh <EQEmu source root> <glm include dir> <fmt include dir> [build dir]
#
# <EQEmu source root>: a clone of github.com/EQEmu/EQEmu at commit 1d9cb5c7 (vanilla upstream main, 2026-11-17;
# no fork sources). Verified 2026: dep dirs may all be upstream's vcpkg include dir (<build>/vcpkg_installed/x64-windows/include).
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

cp "$SRC/zone/mob_movement_manager.cpp" "$SRC/zone/mob_movement_manager.h" "$SRC/zone/position.cpp" 	"$SRC/zone/position.h" "$SRC/zone/pathfinder_interface.h" "$B/src/zone/"
cp "$SRC/common/data_verification.h" "$SRC/common/types.h" "$B/src/common/"
{
	echo "#pragma once"
	echo "#include \"common/types.h\""
	awk '/^struct PlayerPositionUpdateServer_Struct/{p=1} p{print} p&&/^};/{exit}' "$SRC/common/eq_packet_structs.h"
} >"$B/src/common/eq_packet_structs.h"
grep -q "animation" "$B/src/common/eq_packet_structs.h" || { echo "PlayerPositionUpdateServer_Struct not found"; exit 1; }
{
	for f in "float EQ13toFloat" "float EQ19toFloat" "int FloatToEQ13" "int FloatToEQ19" "float EQ12toFloat" 		"int FloatToEQ12" "float EQ10toFloat" "int FloatToEQ10" "float FixHeading"; do
		fn "$SRC/common/misc_functions.cpp" "$f"
	done
} >"$B/src/extract_mv.inc"
[ "$(grep -c '^}' "$B/src/extract_mv.inc")" = 9 ] || { echo "extract_mv.inc: expected 9 functions"; exit 1; }

{
	echo "struct wp_distance { float dist; int index; };"
	fn "$SRC/zone/waypoints.cpp" "void NPC::AI_SetRoambox(float max_distance"
	awk '/^void NPC::AI_SetRoambox\($/{p=1} p{print} p&&/^}/{exit}' "$SRC/zone/waypoints.cpp"
	for f in "void NPC::UpdateWaypoint" "void NPC::CalculateNewWaypoint" "bool wp_distance_pred" \
		"int NPC::GetClosestWaypoint" "void NPC::GetClosestWaypoints" "void NPC::SetWaypointPause" \
		"void NPC::AssignWaypoints"; do
		fn "$SRC/zone/waypoints.cpp" "$f"
	done
	fn "$SRC/zone/entity.cpp" "char *EntityList::MakeNameUnique"
	fn "$SRC/zone/entity.cpp" "char *EntityList::RemoveNumbers"
	fn "$SRC/common/eqtime.cpp" "bool EQTime::IsTimeBefore"
	fn "$SRC/common/eqtime.cpp" "void EQTime::AddMinutes"
	awk '/^Spawn2::Spawn2\(/{p=1} p{print} p&&/^}/{exit}' "$SRC/zone/spawn2.cpp"
	fn "$SRC/zone/spawn2.cpp" "uint32 Spawn2::resetTimer"
	fn "$SRC/zone/spawn2.cpp" "uint32 Spawn2::despawnTimer"
	fn "$SRC/common/strings.cpp" "bool Strings::IsNumber(const std::string &s)"
	fn "$SRC/common/strings.cpp" "int Strings::ToInt(const std::string &s, int fallback)"
} >"$B/src/extract_wp.inc"
n=$(grep -c '^}' "$B/src/extract_wp.inc")
[ "$n" = 18 ] || { echo "extract_wp.inc: expected 18 functions, got $n"; exit 1; }

w() { cygpath -m "$1"; }
VCVARS="C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
FLAGS="/nologo /utf-8 /O2 /EHsc /std:c++20 /MD /W0 /DNDEBUG /DNOMINMAX /D_CRT_SECURE_NO_WARNINGS /DFMT_HEADER_ONLY /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL"
inc() { echo "/I\"$(w "$HERE/$1")\" /I\"$(w "$B/src")\" /I\"$(w "$SRC")\" /I\"$(w "$GLM")\" /I\"$(w "$FMT")\""; }
{
	echo "@echo off"
	echo "call \"$VCVARS\" >nul || exit /b 1"
	echo "cl $FLAGS $(inc shim_sg) /Fo\"$(w "$B/obj")/\" /Fe\"$(w "$B/oracle_sg.exe")\" \"$(w "$HERE/oracle_sg.cpp")\" || exit /b 1"
	echo "cl $FLAGS $(inc shim_mv) /Fo\"$(w "$B/obj")/\" /Fe\"$(w "$B/oracle_mv.exe")\" \"$(w "$HERE/oracle_mv.cpp")\" \"$(w "$B/src/zone/position.cpp")\" || exit /b 1"
	echo "cl $FLAGS $(inc shim_mv) /Fo\"$(w "$B/obj")/\" /Fe\"$(w "$B/oracle_wp.exe")\" \"$(w "$HERE/oracle_wp.cpp")\" \"$(w "$B/src/zone/position.cpp")\" || exit /b 1"
} >"$B/build.bat"
cmd //c "$(w "$B/build.bat")"
mkdir -p "$HERE/vectors"
"$B/oracle_sg.exe" >"$HERE/vectors/spawngroup.txt"
"$B/oracle_mv.exe" >"$HERE/vectors/movement.txt"
"$B/oracle_wp.exe" >"$HERE/vectors/waypoints.txt"
wc -l "$HERE/vectors/"*.txt
