@echo off
rem Build example_mod.dll with MSVC. Run from an "x64 Native Tools Command Prompt for VS".
rem /MT links the CRT statically: MINT resolves a mod's imports from System32 and the game folder only.
cd /d "%~dp0"
cl /nologo /O2 /W4 /MT /LD example_mod.c /Fe:example_mod.dll /link /NOLOGO
