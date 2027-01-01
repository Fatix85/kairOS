@echo off
rem Types what is in the Windows clipboard into the active KairOS window:
rem terminal, chat, Notes... Works when the system was started with
rem run-in-qemu.bat. It does not press Enter - that is left to you.
powershell -NoProfile -Command "$t = Get-Clipboard -Raw; if (-not $t) { Write-Host 'The clipboard is empty.'; exit 1 }; $t = $t.Trim().Replace([string][char]13, ''); try { $c = New-Object Net.Sockets.TcpClient('127.0.0.1', 45510) } catch { Write-Host 'KairOS is not running, or was started in another way.'; exit 1 }; $s = $c.GetStream(); $b = [byte[]](@(2) + [Text.Encoding]::UTF8.GetBytes($t) + @(4)); foreach ($x in $b) { $s.WriteByte($x); $s.Flush(); Start-Sleep -Milliseconds 5 }; Start-Sleep -Milliseconds 300; $c.Close(); Write-Host ('Characters typed: ' + $t.Length)"
if errorlevel 1 pause
