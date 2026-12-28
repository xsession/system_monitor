@echo off
rem Opens the System Monitor dashboard in its own window (Windows).
rem
rem   starter-electron.bat           set up what is missing, then open the window
rem   starter-electron.bat --check   only set up
rem
rem Needs Node.js 22.12 or newer, and Rust to build the monitor. Without Rust, an
rem installed system-monitor is used. SYSTEM_MONITOR_PROGRAM names another one.
setlocal
cd /d "%~dp0"

if "%~1"=="" goto options_ok
if "%~1"=="--check" goto options_ok
echo Unknown option. Use --check or nothing.
exit /b 2
:options_ok

where node >nul 2>nul
if errorlevel 1 goto no_node
where npm >nul 2>nul
if errorlevel 1 goto no_node
node -e "const [a, b] = process.versions.node.split('.').map(Number); process.exit(a === 22 ? +(b < 12) : +(a < 22))"
if errorlevel 1 goto no_node

if defined SYSTEM_MONITOR_PROGRAM goto have_program
where cargo >nul 2>nul
if errorlevel 1 goto installed
echo Building System Monitor; the first time takes some minutes ...
cargo build --release --locked
if errorlevel 1 goto failed
set "SYSTEM_MONITOR_PROGRAM=%~dp0target\release\system-monitor.exe"
if defined CARGO_TARGET_DIR for %%P in ("%CARGO_TARGET_DIR%\release\system-monitor.exe") do set "SYSTEM_MONITOR_PROGRAM=%%~fP"
goto have_program
:installed
for /f "delims=" %%P in ('where system-monitor.exe 2^>nul') do if not defined SYSTEM_MONITOR_PROGRAM set "SYSTEM_MONITOR_PROGRAM=%%P"
if not defined SYSTEM_MONITOR_PROGRAM goto no_program
:have_program
if not exist "%SYSTEM_MONITOR_PROGRAM%" goto no_program

if exist "packaging\electron\node_modules\electron\dist\electron.exe" goto have_electron
echo Getting Electron, about 120 MB ...
call npm --prefix packaging/electron ci
if errorlevel 1 goto failed
node packaging\electron\node_modules\electron\install.js
if errorlevel 1 goto failed
:have_electron

if "%~1"=="--check" goto ready
set "ELECTRON_RUN_AS_NODE="
start "" "packaging\electron\node_modules\electron\dist\electron.exe" "%~dp0packaging\electron"
exit /b 0

:ready
echo Everything is ready.
exit /b 0
:no_node
echo Node.js 22.12 or newer is missing. Install it from https://nodejs.org
goto failed
:no_program
echo System Monitor was not found. Install Rust from https://rustup.rs, or System Monitor itself.
goto failed
:failed
rem Keeps the message visible after a double click.
pause
exit /b 1
