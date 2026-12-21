@echo off
rem One-time toolchain setup for this project on Windows (see porting\TOOLCHAIN.md).
rem   1. downloads a portable MinGW-w64 (WinLibs) into porting\toolchain\mingw64
rem   2. builds porting\toolchain\bin\rustc-wrap.exe from rustc-wrap.rs
rem Nothing outside the project directory is installed or modified.
setlocal
set "TOOL=%~dp0"
if not exist "%TOOL%mingw64\bin\dlltool.exe" (
    echo Downloading WinLibs MinGW-w64 ...
    set "URL=https://github.com/brechtsanders/winlibs_mingw/releases/download/16.2.0posix-23.1.3-14.0.0-ucrt-r3/winlibs-x86_64-posix-seh-gcc-16.2.0-mingw-w64ucrt-14.0.0-r3.zip"
    set "ZIP=%TEMP%\odoo_winlibs.zip"
    powershell -NoProfile -Command "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri '%URL%' -OutFile '%ZIP%' -TimeoutSec 1800; Get-FileHash '%ZIP%' -Algorithm SHA256 | ForEach-Object { 'SHA256 ' + $_.Hash }" || exit /b 1
    tar -xf "%TEMP%\odoo_winlibs.zip" -C "%TOOL%" || exit /b 1
    del "%TEMP%\odoo_winlibs.zip"
)
call "%TOOL%build.cmd" || exit /b 1
echo.
echo Toolchain ready. Verify with:  c.cmd check --workspace
endlocal
