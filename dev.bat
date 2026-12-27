@echo off
cd /d G:\project\project\web\tela-studio
echo Starting TELA Studio (Hot Reload Dev Mode)...
pnpm tauri:dev
if errorlevel 1 pause
