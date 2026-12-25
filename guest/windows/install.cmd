@echo off
rem Runs instead of the installer, which would ask for a key in some discs: puts the system in the disk as
rem Microsoft does in its guide for manufacturers, and says through the serial port how it goes.
echo installation: begun>COM1
for %%d in (C D E F G H I J) do for %%f in (wim esd) do if exist %%d:\sources\install.%%f set image=%%d:\sources\install.%%f
for %%e in (@editions@) do if not defined edition dism /English /Get-ImageInfo /ImageFile:%image% /Name:%%e >nul && set edition=%%~e
if not defined edition goto other
echo %edition%>COM1
dism /English /Get-ImageInfo /ImageFile:%image% /Name:"%edition%" | find /i "@language@" >nul || goto language
diskpart /s %~dp0disk.txt || goto failed
dism /English /Apply-Image /ImageFile:%image% /Name:"%edition%" /ApplyDir:W:\ || goto failed
md W:\Windows\Panther
copy %~dp0Unattend.xml W:\Windows\Panther\unattend.xml || goto failed
W:\Windows\System32\bcdboot W:\Windows /s S: /f UEFI || goto failed
echo The system is in the disk>COM1
wpeutil reboot
goto wait
:other
dism /English /Get-ImageInfo /ImageFile:%image% | find "Name :">COM1
echo The disc does not have the edition that is needed>COM1
goto failed
:language
echo The disc is in another language, and not in @language@>COM1
:failed
echo installation: failed>COM1
wpeutil shutdown
:wait
rem Without this, the installer would go on.
ping -n 600 127.0.0.1 >nul
goto wait
