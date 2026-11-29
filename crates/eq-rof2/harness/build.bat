@echo off
rem Builds the C++ oracle: the server's real rof2.cpp + a capture stream, linked against the server's common.lib.
rem   EQEMU_CPP_DIR    the C++ tree whose common/ is compiled (rof2.cpp and the headers)
rem   EQEMU_BUILD_TREE the tree that holds Build\ (common.lib), vcpkg\, submodules\ and libs\ (default: EQEMU_CPP_DIR)
setlocal
if "%EQEMU_CPP_DIR%"=="" (echo set EQEMU_CPP_DIR to the EQEmu C++ source tree & exit /b 1)
set SRV=%EQEMU_CPP_DIR%
set T=%EQEMU_BUILD_TREE%
if "%T%"=="" set T=%SRV%
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set B=%T%\Build
set VC=%T%\vcpkg\vcpkg-export-x64\installed\x64-windows
cd /d "%~dp0"
if not exist build mkdir build
cd build
cl /nologo /c /O2 /MD /EHsc /std:c++20 /bigobj /utf-8 /W0 ^
 /DWIN32 /D_WINDOWS /DNDEBUG /D_CRT_SECURE_NO_WARNINGS /DNOMINMAX /D_HAS_AUTO_PTR_ETC /DGLM_FORCE_RADIANS /DGLM_FORCE_CTOR_INIT /DGLM_ENABLE_EXPERIMENTAL /DEQEMU_USE_OPENSSL /DCPPHTTPLIB_OPENSSL_SUPPORT /DENABLE_SECURITY /DBOOST_BIND_GLOBAL_PLACEHOLDERS ^
 /I"%SRV%\common\Patches" /I"%SRV%" /I"%SRV%\common" /I"%VC%\include" /I"%VC%\include\mysql" /I"%T%\submodules\glm" /I"%T%\submodules\cereal\include" /I"%T%\submodules\fmt\include" /I"%T%\submodules\libuv\include" /I"%T%\libs\zlibng" /I"%B%\libs\zlibng" ^
 ..\oracle.cpp "%SRV%\common\struct_strategy.cpp" "%SRV%\common\opcodemgr.cpp" "%SRV%\common\emu_opcodes.cpp" || exit /b 1
link /nologo /OUT:oracle.exe oracle.obj struct_strategy.obj opcodemgr.obj emu_opcodes.obj ^
 "%B%\bin\RelWithDebInfo\common.lib" "%B%\submodules\fmt\RelWithDebInfo\fmt.lib" "%VC%\lib\libmariadb.lib" "%B%\libs\zlibng\RelWithDebInfo\zlib-ng.lib" "%B%\submodules\libuv\RelWithDebInfo\uv_a.lib" "%VC%\lib\libssl.lib" "%VC%\lib\libcrypto.lib" "%VC%\lib\libsodium.lib" ws2_32.lib psapi.lib iphlpapi.lib userenv.lib user32.lib advapi32.lib dbghelp.lib shell32.lib ole32.lib || exit /b 1
