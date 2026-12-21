@echo off
rem Cargo wrapper for this project. It puts on PATH:
rem   - the rustup toolchain, which is where cargo lives on this machine
rem     (C:\Users\<you>\.cargo\bin), and
rem   - the portable MinGW-w64 in porting\toolchain\mingw64\bin, for the rare
rem     build step that needs a C compiler (see docs\ARCHITECTURE.md).
rem
rem   c.cmd check -p odoo-tools        (any cargo subcommand)
set "PATH=%~dp0porting\toolchain\mingw64\bin;%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0"
cargo %*
