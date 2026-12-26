@echo off
chcp 65001 >nul
title GPT白龙娘 - 绿幕视频一键转桌宠动画工具
cd /d "%~dp0"

where python >nul 2>nul
if %ERRORLEVEL% EQU 0 (
    python "tools\veo_to_sprite.py" %*
    goto :end
)

where py >nul 2>nul
if %ERRORLEVEL% EQU 0 (
    py -3 "tools\veo_to_sprite.py" %*
    goto :end
)

if exist "%LOCALAPPDATA%\Programs\Python\Python312\python.exe" (
    "%LOCALAPPDATA%\Programs\Python\Python312\python.exe" "tools\veo_to_sprite.py" %*
    goto :end
)

echo [错误] 未检测到 Python 3 环境，请先安装 Python (需包含 opencv-python, pillow, numpy)。

:end
echo.
pause
