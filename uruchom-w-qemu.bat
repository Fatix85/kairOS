@echo off
rem Uruchamia KairOS-a w emulatorze QEMU (okno 1024x768, 64 MB pamieci).
rem Emulator daje systemowi karte sieciowa i dostep do Internetu przez Windowsa.
rem Dzwiek idzie przez glosniki Windowsa. Gdyby emulator nie chcial wystartowac
rem z powodu "audiodev", usun z ostatniej linii fragment od -audiodev do audiodev=snd.
rem Zmiany na dysku systemu (pliki, ustawienia) zapisuja sie w pliku obrazu.
setlocal
set IMG=%~dp0obrazy\kairos-0.10-frania.img
set QEMU=qemu-system-i386.exe
where %QEMU% >nul 2>nul
if errorlevel 1 set QEMU="%ProgramFiles%\qemu\qemu-system-i386.exe"
if not exist %QEMU% (
  where qemu-system-i386.exe >nul 2>nul
  if errorlevel 1 (
    echo Nie znaleziono QEMU. Zainstaluj je ze strony https://www.qemu.org/download/#windows
    pause
    exit /b 1
  )
)
%QEMU% -drive format=raw,file="%IMG%" -m 64 -rtc base=localtime -audiodev dsound,id=snd -device intel-hda -device hda-duplex,audiodev=snd -name KairOS
