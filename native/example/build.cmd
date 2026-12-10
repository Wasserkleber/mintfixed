@echo off
rem Build example_mod.dll with MSVC. Run from an "x64 Native Tools Command Prompt for VS".
cd /d "%~dp0"
cl /nologo /O2 /W4 /LD example_mod.c /Fe:example_mod.dll /link /NOLOGO
