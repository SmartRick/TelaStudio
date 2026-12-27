@echo off
cd /d "%~dp0"
echo Starting TELA Studio (Hot Reload Dev Mode)...
pnpm tauri:dev
if errorlevel 1 pause
