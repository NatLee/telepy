@echo off
rem dockur/windows copies /oem to C:\OEM and runs this file once Windows is installed. What follows is a task that
rem runs as SYSTEM at every start, so that it goes on after the restart (phase.ps1 says what it does).
rem Plain ASCII on purpose: cmd.exe reads this file in the system's code page.
rem The screen stays on: the job tells a Windows that has stopped from one that is silent by whether the clock on it moves.
powercfg /change monitor-timeout-ac 0 > C:\OEM\task.log 2>&1
powercfg /change standby-timeout-ac 0 >> C:\OEM\task.log 2>&1
schtasks /Create /TN telepy-clean /SC ONSTART /RU SYSTEM /RL HIGHEST /F /TR "powershell -NoProfile -ExecutionPolicy Bypass -File C:\OEM\phase.ps1" >> C:\OEM\task.log 2>&1
schtasks /Run /TN telepy-clean >> C:\OEM\task.log 2>&1
