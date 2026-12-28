@echo off
rem Uruchamia KairOS-a w emulatorze QEMU.
rem
rem System pracuje na Twoim wlasnym dysku: obrazy\moj-kairos.img. Powstaje przy
rem pierwszym uruchomieniu i zostaja na nim pliki i ustawienia (takze klucz API,
rem wiec nikomu go nie dawaj). Nowa wersja systemu wymienia na nim tylko sam
rem system. Zeby zaczac od zera, skasuj ten plik.
rem
rem Ctrl+Alt+F  pelny ekran i z powrotem      Ctrl+Alt+G  zwalnia mysz
rem Rozmiar obrazu zmienia polecenie "screen" w terminalu KairOS-a.
rem Dzwiek idzie przez glosniki Windowsa. Gdyby emulator nie chcial wystartowac
rem z powodu "audiodev", usun z ostatniej linii fragment od -audiodev do audiodev=snd.
rem Port szeregowy (tylko z tego komputera) sluzy skryptowi wklej-do-kairosa.bat.
setlocal
set NOWY=%~dp0obrazy\kairos-0.12-frania.img
set DYSK=%~dp0obrazy\moj-kairos.img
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
if not exist "%DYSK%" (
  copy "%NOWY%" "%DYSK%" >nul
) else (
  rem Pierwsze 2 MB obrazu to program startowy i jadro; dalej sa Twoje pliki.
  powershell -NoProfile -Command "$ErrorActionPreference = 'Stop'; $b = New-Object byte[] 2097152; $s = [IO.File]::OpenRead($env:NOWY); $n = $s.Read($b, 0, $b.Length); $s.Close(); if ($n -ne $b.Length) { exit 1 }; $d = [IO.File]::Open($env:DYSK, 'Open', 'Write'); $d.Write($b, 0, $n); $d.Close()"
  if errorlevel 1 (
    echo Nie udalo sie zaktualizowac systemu. Czy KairOS nie jest juz uruchomiony?
    pause
    exit /b 1
  )
)
%QEMU% -drive format=raw,file="%DYSK%" -m 256 -rtc base=localtime -display gtk,zoom-to-fit=on -audiodev dsound,id=snd -device intel-hda -device hda-duplex,audiodev=snd -serial tcp:127.0.0.1:45510,server=on,wait=off -name KairOS
if errorlevel 1 pause
