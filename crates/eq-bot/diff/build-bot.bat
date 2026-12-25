@echo off
rem eq-bot differential harness: vanilla 1d9cb5c world, zone, loginserver (+ucs) in a separate build dir.
rem Set EQBOT_BUILD_ROOT to a folder holding the upstream tree in src\. Run from a prompt where cl is found
rem (an x64 Native Tools prompt), or set VCVARS64 to the path of vcvars64.bat.
if "%EQBOT_BUILD_ROOT%"=="" (echo set EQBOT_BUILD_ROOT first & exit /b 1)
set ROOT=%EQBOT_BUILD_ROOT%
if not "%VCVARS64%"=="" call "%VCVARS64%" >nul || exit /b 1
set VCPKG_ROOT=%ROOT%\src\submodules\vcpkg
set VCPKG_DOWNLOADS=%ROOT%\vcpkg-downloads
set VCPKG_DEFAULT_BINARY_CACHE=%ROOT%\vcpkg-bincache
set VCPKG_MAX_CONCURRENCY=2
set VCPKG_DISABLE_METRICS=1
cd /d %ROOT%\src || exit /b 1
cmake -S . -B %ROOT%\build-bot -G "Visual Studio 17 2022" -A x64 -DCMAKE_TOOLCHAIN_FILE=%VCPKG_ROOT%\scripts\buildsystems\vcpkg.cmake -DEQEMU_BUILD_PERL=OFF -DEQEMU_BUILD_LUA=OFF -DEQEMU_BUILD_LOGIN=ON -DEQEMU_BUILD_CLIENT_FILES=OFF -DEQEMU_BUILD_PCH=ON -DCMAKE_DISABLE_FIND_PACKAGE_PerlLibs=ON || exit /b 2
cmake --build %ROOT%\build-bot --config RelWithDebInfo --target world zone loginserver shared_memory ucs -- /m:1 /p:CL_MPCount=2 /v:minimal || exit /b 3
echo BUILD_OK
