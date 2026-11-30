@echo off
rem Builds the C++ oracle: upstream EQEmu's real rof2.cpp (one line patched, see patch_rof2.py) + a capture
rem stream, linked against upstream's common.lib.
rem   EQEMU_CPP_DIR  the upstream source tree (1d9cb5c): rof2.cpp and the headers
rem   EQEMU_BUILD    the CMake build dir of that tree, configured with vcpkg, with the `common` target built
rem   EQEMU_CONFIG   the build configuration of common.lib (default RelWithDebInfo)
setlocal
if "%EQEMU_CPP_DIR%"=="" (echo set EQEMU_CPP_DIR to the upstream EQEmu source tree & exit /b 1)
if "%EQEMU_BUILD%"=="" (echo set EQEMU_BUILD to the CMake build dir & exit /b 1)
set SRV=%EQEMU_CPP_DIR%
set B=%EQEMU_BUILD%
if "%EQEMU_CONFIG%"=="" set EQEMU_CONFIG=RelWithDebInfo
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set V=%B%\vcpkg_installed\x64-windows
cd /d "%~dp0"
if not exist build mkdir build
cd build
python ..\patch_rof2.py "%SRV%\common\patches\rof2.cpp" rof2_oracle.cpp || exit /b 1
cl /nologo /c /O2 /MD /EHsc /std:c++20 /bigobj /utf-8 /W0 ^
 /DWIN32 /D_WINDOWS /DNDEBUG /D_CRT_SECURE_NO_WARNINGS /DNOMINMAX /DWIN32_LEAN_AND_MEAN /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL /DENABLE_SECURITY /DCPPHTTPLIB_OPENSSL_SUPPORT /DBOOST_BIND_GLOBAL_PLACEHOLDERS /DCRASH_LOGGING /DFMT_SHARED /DUSING_UV_SHARED=1 ^
 /I"%SRV%\common\Patches" /I"%CD%" /I"%SRV%" /I"%SRV%\common" /I"%SRV%\submodules\websocketpp" /I"%V%\include" /I"%V%\include\mysql" ^
 ..\oracle.cpp "%SRV%\common\struct_strategy.cpp" "%SRV%\common\opcodemgr.cpp" "%SRV%\common\emu_opcodes.cpp" || exit /b 1
link /nologo /OUT:oracle.exe oracle.obj struct_strategy.obj opcodemgr.obj emu_opcodes.obj ^
 "%B%\bin\%EQEMU_CONFIG%\common.lib" "%V%\lib\fmt.lib" "%V%\lib\libmariadb.lib" "%V%\lib\uv.lib" "%V%\lib\zlib.lib" "%V%\lib\libssl.lib" "%V%\lib\libcrypto.lib" "%V%\lib\libsodium.lib" ws2_32.lib psapi.lib iphlpapi.lib userenv.lib user32.lib advapi32.lib dbghelp.lib shell32.lib ole32.lib crypt32.lib || exit /b 1
rem the DLLs common.lib needs at run time
for %%D in (fmt.dll libcrypto-3-x64.dll libmariadb.dll libssl-3-x64.dll uv.dll zlib1.dll) do copy /y "%B%\bin\%EQEMU_CONFIG%\%%D" . >nul
