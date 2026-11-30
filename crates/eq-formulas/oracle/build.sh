#!/bin/sh
# Builds the oracle with MSVC (the compiler the Windows server is built with) and regenerates
# ../tests/vectors. Usage: build.sh <upstream EQEmu 1d9cb5c tree>
set -e
here=$(cd "$(dirname "$0")" && pwd)
src=$(cd "$1" && pwd)
out=${2:-$here/../../../target/oracle}
mkdir -p "$out" "$here/../tests/vectors"
python "$here/extract.py" "$src" "$here/functions.txt" "$out/extracted.inc"
( cd "$out" && echo "zone/common.h @focusType focus_type.inc" > types.txt && python "$here/extract.py" "$src" types.txt /dev/null )
cat > "$out/build.bat" <<BAT
@call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul
cl /nologo /std:c++20 /EHsc /O2 /W0 /I"$(cygpath -w "$src")" /I"$(cygpath -w "$here")" /I"$(cygpath -w "$out")" "$(cygpath -w "$here/harness.cpp")" /Fe"$(cygpath -w "$out/oracle.exe")" /Fo"$(cygpath -w "$out")\\\\"
BAT
rm -f "$out/oracle.exe"
cmd //c "$(cygpath -w "$out/build.bat")"
"$out/oracle.exe" "$here/../tests/vectors"
