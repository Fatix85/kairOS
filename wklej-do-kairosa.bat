@echo off
rem Wpisuje to, co jest w schowku Windowsa, do aktywnego okna KairOS-a:
rem terminala, czatu, Notes... Dziala, gdy system uruchomiono przez
rem uruchom-w-qemu.bat. Entera nie wciska - to robisz sam.
powershell -NoProfile -Command "$t = Get-Clipboard -Raw; if (-not $t) { Write-Host 'Schowek jest pusty.'; exit 1 }; $t = $t.Trim().Replace([string][char]13, ''); try { $c = New-Object Net.Sockets.TcpClient('127.0.0.1', 45510) } catch { Write-Host 'KairOS nie dziala albo zostal uruchomiony starszym skryptem.'; exit 1 }; $s = $c.GetStream(); $b = [byte[]](@(2) + [Text.Encoding]::UTF8.GetBytes($t) + @(4)); foreach ($x in $b) { $s.WriteByte($x); $s.Flush(); Start-Sleep -Milliseconds 5 }; Start-Sleep -Milliseconds 300; $c.Close(); Write-Host ('Wpisano znakow: ' + $t.Length)"
if errorlevel 1 pause
