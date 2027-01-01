@echo off
cd /d "%~dp0"
title Frankenstein teste - %~n1
set "SUSPECT_NATIVE_HOME=%~dp0dados"
if not defined SUSPECT_NATIVE_GAME_DIR (echo Defina SUSPECT_NATIVE_GAME_DIR com a pasta do jogo & exit /b 1)
set "SUSPECT_NATIVE_SCENE=%~dp0..\cena.txt"
set "SUSPECT_NATIVE_SCENE_END=quit"
set "SUSPECT_NATIVE_SCENE_SHOTS=%~dp0fotos"
set "SUSPECT_NATIVE_PC_RENDER_TIMES=1"
set "SUSPECT_NATIVE_PC_RENDER_TIMES_NAMED=400"
set "SUSPECT_NATIVE_NO_FETCH=1"
set "SUSPECT_NATIVE_SKIP_INTRO=all"
set "SUSPECT_NATIVE_SKIP_START=on"
set "SUSPECT_NATIVE_FRAME_RATE=unlimited"
set "SUSPECT_NATIVE_PACE=off"
if exist "%~dp0extra.cmd" call "%~dp0extra.cmd"
"%~dp0frankenstein.exe" run "%SUSPECT_NATIVE_GAME_DIR%\game_scarlett_master.exe" --execute < nul > "%~dp0saida.txt" 2>&1