@echo off
setlocal
cd /d "%~dp0"

echo [1/3] Building Lumen browser (release)...
cargo build --release
if errorlevel 1 exit /b %errorlevel%

echo [2/3] Building Lumen installer (release)...
pushd installer
cargo build --release
set "ERR=%errorlevel%"
popd
if not "%ERR%"=="0" exit /b %ERR%

echo [3/3] Updating LumenSetup.exe...
copy /y "installer\target\release\lumen-setup.exe" "..\LumenSetup.exe" >nul
if errorlevel 1 exit /b %errorlevel%

echo Done: target\release\lumen.exe and ..\LumenSetup.exe
endlocal
