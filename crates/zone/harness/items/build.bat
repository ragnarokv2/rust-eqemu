@echo off
rem SPDX-License-Identifier: GPL-3.0-or-later
rem Builds the item/inventory oracle from the REAL upstream EQEmu sources (no prebuilt common.lib).
rem   EQEMU_CPP_DIR  upstream EQEmu tree (required; github.com/EQEmu/EQEmu at commit 1d9cb5c7, the vanilla commit this crate is
rem                  ported from; tests/vectors/inventory.txt was regenerated from it and reproduced byte for byte).
rem                  Header-only deps can be taken from upstream's vcpkg install: set FMT_DIR and CEREAL_DIR both to
rem                  <build>cpkg_installedd-windows (UPSTREAM_BUILD.md, private repo).
rem   FMT_DIR        fmt source tree (header-only use; default: build\deps\fmt-11.0.2, downloaded with curl)
rem   CEREAL_DIR     cereal source tree (header-only; default: build\deps\cereal-1.3.2, downloaded with curl)
setlocal
if "%EQEMU_CPP_DIR%"=="" (echo set EQEMU_CPP_DIR to an upstream EQEmu source tree, github.com/EQEmu/EQEmu at 1d9cb5c & exit /b 1)
set SRV=%EQEMU_CPP_DIR%
cd /d "%~dp0"
if not exist build\deps mkdir build\deps
if "%FMT_DIR%"=="" set FMT_DIR=%~dp0build\deps\fmt-11.0.2
if "%CEREAL_DIR%"=="" set CEREAL_DIR=%~dp0build\deps\cereal-1.3.2
if not exist "%FMT_DIR%\include\fmt\format.h" (
  curl -sSL -o build\deps\fmt.tgz https://github.com/fmtlib/fmt/archive/refs/tags/11.0.2.tar.gz || exit /b 1
  tar -xzf build\deps\fmt.tgz -C build\deps || exit /b 1
)
if not exist "%CEREAL_DIR%\include\cereal\cereal.hpp" (
  curl -sSL -o build\deps\cereal.tgz https://github.com/USCiLab/cereal/archive/refs/tags/v1.3.2.tar.gz || exit /b 1
  tar -xzf build\deps\cereal.tgz -C build\deps || exit /b 1
)
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
cd build
set C=%SRV%\common
cl /nologo /O2 /MD /EHsc /std:c++20 /bigobj /utf-8 /W0 /Fe:oracle.exe ^
 /DWIN32 /D_WINDOWS /DNDEBUG /D_CRT_SECURE_NO_WARNINGS /DNOMINMAX /DFMT_HEADER_ONLY /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL ^
 /I"%~dp0shim" /I"%SRV%" /I"%C%" /I"%FMT_DIR%\include" /I"%CEREAL_DIR%\include" ^
 ..\oracle.cpp ..\stubs.cpp ..\eq_limits_tu.cpp ^
 "%C%\item_instance.cpp" "%C%\inventory_profile.cpp" "%C%\item_data.cpp" "%C%\emu_versions.cpp" "%C%\emu_constants.cpp" ^
 "%C%\races.cpp" "%C%\classes.cpp" "%C%\deity.cpp" "%C%\strings.cpp" "%C%\strings_legacy.cpp" "%C%\strings_misc.cpp" "%C%\light_source.cpp" ^
 "%C%\textures.cpp" "%C%\timer.cpp" "%C%\memory_buffer.cpp" ^
 /link /NODEFAULTLIB:libcmt || exit /b 1
