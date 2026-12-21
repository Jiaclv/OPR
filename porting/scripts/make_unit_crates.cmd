@echo off
rem Regenerates the per-unit scratch crates under porting\tmp\units (see
rem porting\scripts\make_unit_crates.ps1). Idempotent.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0make_unit_crates.ps1" %*
