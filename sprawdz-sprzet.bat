@echo off
rem Zapisuje liste urzadzen tego komputera do pliku sprzet.txt (obok tego skryptu).
rem Niczego nie zmienia w systemie; tylko odczytuje to, co widzi Menedzer urzadzen.
rem Wynik sluzy do ustalenia, jakie sterowniki KairOS musi dostac dla tej maszyny.
powershell -NoProfile -Command "Get-PnpDevice -PresentOnly | Where-Object { $_.Class -in 'Display','Monitor','Media','AudioEndpoint','Net','Bluetooth','USB','HIDClass','Keyboard','Mouse','SCSIAdapter','DiskDrive','System','SoftwareComponent','Firmware','Camera','Battery' } | Sort-Object Class, FriendlyName | ForEach-Object { '{0,-18} {1,-60} {2}' -f $_.Class, $_.FriendlyName, (($_.HardwareID | Select-Object -First 1)) } | Out-File -Encoding utf8 '%~dp0sprzet.txt'"
echo.
echo Gotowe: %~dp0sprzet.txt
pause
