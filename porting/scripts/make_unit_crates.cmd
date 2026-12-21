@echo off
rem Regenerates the per-unit scratch crates under porting\tmp\units (see
rem porting\scripts\make_unit_crates.ps1). Idempotent.
rem   make_unit_crates.cmd                  all units
rem   make_unit_crates.cmd tools-e tools-f  only these units
if "%~1"=="" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0make_unit_crates.ps1"
) else (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0make_unit_crates.ps1" -Only "%*"
)
