@echo off
rem Opens LayGu Viewer. Builds it first if it has not been built yet.
setlocal
cd /d "%~dp0"
set "EXE=viewer\target\release\laygu-viewer.exe"

if exist "%EXE%" goto run

echo LayGu Viewer has not been built yet. Building it now (first time only, a few minutes)...
where npm >nul 2>nul || (echo Node.js is required: https://nodejs.org & pause & exit /b 1)
where cargo >nul 2>nul || (echo Rust is required: https://rustup.rs & pause & exit /b 1)
pushd viewer\app
if not exist node_modules call npm install || (popd & pause & exit /b 1)
call npx tauri build || (popd & pause & exit /b 1)
popd

:run
start "" "%EXE%"
