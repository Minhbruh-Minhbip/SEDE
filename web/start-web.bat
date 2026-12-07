@echo off
set SCRIPT_DIR=%~dp0
if exist "%SCRIPT_DIR%..\spine_toolkit_web.exe" (
  "%SCRIPT_DIR%..\spine_toolkit_web.exe" --web-dir "%SCRIPT_DIR%" %*
  exit /b %errorlevel%
)
if exist "%SCRIPT_DIR%..\spine_toolkit_gui.exe" (
  "%SCRIPT_DIR%..\spine_toolkit_gui.exe" --web --web-dir "%SCRIPT_DIR%" %*
  exit /b %errorlevel%
)
if exist "%SCRIPT_DIR%..\target\debug\spine_toolkit_web.exe" (
  "%SCRIPT_DIR%..\target\debug\spine_toolkit_web.exe" --web-dir "%SCRIPT_DIR%" %*
  exit /b %errorlevel%
)
python -m http.server 8765 --directory "%SCRIPT_DIR%"
