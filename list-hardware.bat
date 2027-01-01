@echo off
rem Writes the list of this computer's devices to hardware.txt (next to this
rem script). It changes nothing; it only reads what Device Manager shows.
rem The list tells which drivers KairOS needs for this machine.
powershell -NoProfile -Command "Get-PnpDevice -PresentOnly | Where-Object { $_.Class -in 'Display','Monitor','Media','AudioEndpoint','Net','Bluetooth','USB','HIDClass','Keyboard','Mouse','SCSIAdapter','DiskDrive','System','SoftwareComponent','Firmware','Camera','Battery' } | Sort-Object Class, FriendlyName | ForEach-Object { '{0,-18} {1,-60} {2}' -f $_.Class, $_.FriendlyName, (($_.HardwareID | Select-Object -First 1)) } | Out-File -Encoding utf8 '%~dp0hardware.txt'"
echo.
echo Done: %~dp0hardware.txt
pause
