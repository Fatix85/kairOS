@echo off
rem Runs KairOS in the QEMU emulator.
rem
rem The system works on your own disk, images\my-kairos.img. It is made at the
rem first run, and your files and settings stay on it (the API key too, so do
rem not give it to anyone). A new version replaces only the system on it. To
rem start from nothing, delete that file.
rem
rem Ctrl+Alt+F  full screen and back          Ctrl+Alt+G  releases the mouse
rem The "screen" command in the KairOS terminal changes the size of the picture.
rem Sound goes through the Windows speakers. Should the emulator refuse to start
rem because of "audiodev", remove the part from -audiodev to audiodev=snd from
rem the last command.
rem The serial port (only from this computer) serves paste-into-kairos.bat.
setlocal
set NEW=%~dp0images\kairos-0.12-frania.img
set DISK=%~dp0images\my-kairos.img
set QEMU=qemu-system-i386.exe
where %QEMU% >nul 2>nul
if errorlevel 1 set QEMU="%ProgramFiles%\qemu\qemu-system-i386.exe"
if not exist %QEMU% (
  where qemu-system-i386.exe >nul 2>nul
  if errorlevel 1 (
    echo QEMU was not found. Install it from https://www.qemu.org/download/#windows
    pause
    exit /b 1
  )
)
rem Before January 2027 the disk had a Polish name; take it over.
if not exist "%DISK%" if exist "%~dp0obrazy\moj-kairos.img" move "%~dp0obrazy\moj-kairos.img" "%DISK%" >nul
if not exist "%DISK%" if exist "%~dp0images\moj-kairos.img" move "%~dp0images\moj-kairos.img" "%DISK%" >nul
if not exist "%DISK%" (
  copy "%NEW%" "%DISK%" >nul
) else (
  rem The first 2 MB are the loader and the kernel; your files come after them.
  powershell -NoProfile -Command "$ErrorActionPreference = 'Stop'; $b = New-Object byte[] 2097152; $s = [IO.File]::OpenRead($env:NEW); $n = $s.Read($b, 0, $b.Length); $s.Close(); if ($n -ne $b.Length) { exit 1 }; $d = [IO.File]::Open($env:DISK, 'Open', 'Write'); $d.Write($b, 0, $n); $d.Close()"
  if errorlevel 1 (
    echo The system could not be updated. Is KairOS running already?
    pause
    exit /b 1
  )
)
%QEMU% -drive format=raw,file="%DISK%" -m 256 -rtc base=localtime -display gtk,zoom-to-fit=on -audiodev dsound,id=snd -device intel-hda -device hda-duplex,audiodev=snd -serial tcp:127.0.0.1:45510,server=on,wait=off -name KairOS
if errorlevel 1 pause
