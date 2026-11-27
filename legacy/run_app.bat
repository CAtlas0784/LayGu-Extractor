@echo off
title InfiniteLaygu Extractor - Universal Game Asset Suite
cd /d "%~dp0"

echo ========================================================
echo   InfiniteLaygu Extractor - Universal Game Asset Suite
echo ========================================================
echo.

set "PY_CMD="

where python >nul 2>nul
if %errorlevel% equ 0 (
    set "PY_CMD=python"
) else (
    where py >nul 2>nul
    if %errorlevel% equ 0 (
        set "PY_CMD=py -3"
    ) else (
        if exist "C:\Python314\python.exe" (
            set "PY_CMD=C:\Python314\python.exe"
        )
    )
)

if "%PY_CMD%"=="" (
    echo [ERROR] Python not found in PATH or standard location.
    echo Please make sure Python 3.10+ is installed and added to PATH.
    echo.
    pause
    exit /b 1
)

echo Starting GUI Application with %PY_CMD% ...
%PY_CMD% app.py

if errorlevel 1 (
    echo.
    echo [ERROR] Application stopped with an error code (%errorlevel%).
    pause
)

