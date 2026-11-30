@echo off
rem eq-bot differential harness: vanilla 1d9cb5c world, zone, loginserver (+ucs) in a separate build dir.
set ROOT=C:\eqdev\scratch-upstream-build
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set PATH=%PATH:C:\Strawberry\c\bin;=%
set PATH=%PATH:C:\Strawberry\perl\bin;=%
set PATH=%PATH:C:\Strawberry\perl\site\bin;=%
set VCPKG_ROOT=%ROOT%\src\submodules\vcpkg
set VCPKG_DOWNLOADS=%ROOT%\vcpkg-downloads
set VCPKG_DEFAULT_BINARY_CACHE=%ROOT%\vcpkg-bincache
set VCPKG_MAX_CONCURRENCY=2
set VCPKG_DISABLE_METRICS=1
cd /d %ROOT%\src || exit /b 1
cmake -S . -B %ROOT%\build-bot -G "Visual Studio 17 2022" -A x64 -DCMAKE_TOOLCHAIN_FILE=%VCPKG_ROOT%\scripts\buildsystems\vcpkg.cmake -DEQEMU_BUILD_PERL=OFF -DEQEMU_BUILD_LUA=OFF -DEQEMU_BUILD_LOGIN=ON -DEQEMU_BUILD_CLIENT_FILES=OFF -DEQEMU_BUILD_PCH=ON -DCMAKE_DISABLE_FIND_PACKAGE_PerlLibs=ON || exit /b 2
cmake --build %ROOT%\build-bot --config RelWithDebInfo --target world zone loginserver shared_memory -- /m:1 /p:CL_MPCount=2 /v:minimal || exit /b 3
echo BUILD_OK
