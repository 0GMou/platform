@echo off
rem Runs before the installer does anything, and says through the serial port how it goes.
echo installation: begun>COM1
rem A machine of a lab is not a computer that anyone buys: these are the parts that Windows 11 asks for.
for %%n in (BypassTPMCheck BypassSecureBootCheck BypassCPUCheck BypassRAMCheck) do reg add HKLM\SYSTEM\Setup\LabConfig /v %%n /t REG_DWORD /d 1 /f
for %%d in (C D E F G H I J) do for %%f in (wim esd swm) do if exist %%d:\sources\install.%%f set image=%%d:\sources\install.%%f
dism /English /Get-ImageInfo /ImageFile:%image% /Name:"@edition@" && exit /b 0
rem The installer would ask for it, and nobody is in front.
dism /English /Get-ImageInfo /ImageFile:%image% | find "Name :">COM1
echo The disc does not have this edition: @edition@>COM1
echo installation: failed>COM1
wpeutil shutdown
