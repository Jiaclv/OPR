@echo off
rem Builds porting\toolchain\bin\rustc-wrap.exe (see rustc-wrap.rs).
rem Needs only rustc: no dependencies, so it works on a machine where the
rem dlltool problem is not fixed yet.
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if not exist "%~dp0bin" mkdir "%~dp0bin"
rustc --edition 2021 -O -o "%~dp0bin\rustc-wrap.exe" "%~dp0rustc-wrap.rs" || exit /b 1
echo Built %~dp0bin\rustc-wrap.exe
