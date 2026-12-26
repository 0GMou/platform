@echo off
rem Runs instead of the installer, which would ask for a key in some discs: puts the system in the disk as
rem Microsoft does in its guide for manufacturers. Here there is no serial port yet, so what goes wrong is
rem left in the disk, where the application looks for it.
diskpart /s %~dp0disk.txt || goto end
set said=S:\said.txt
echo installation: said>%said%
for %%d in (C D E F G H I J) do for %%f in (wim esd) do if exist %%d:\sources\install.%%f set image=%%d:\sources\install.%%f
dism /English /Get-ImageInfo /ImageFile:%image% >X:\editions.txt
for %%e in (@editions@) do for /f "usebackq tokens=1,* delims=:" %%a in (X:\editions.txt) do call :look "%%~e" "%%a" "%%b"
if not defined found goto other
dism /English /Get-ImageInfo /ImageFile:%image% /Index:%found% >X:\edition.txt
find /i "@language@" X:\edition.txt >nul || goto language
dism /English /Apply-Image /ImageFile:%image% /Index:%found% /ApplyDir:W:\ >X:\applied.txt || goto copy
md W:\Windows\Panther
copy %~dp0Unattend.xml W:\Windows\Panther\unattend.xml >>%said% 2>&1 || goto failed
W:\Windows\System32\bcdboot W:\Windows /s S: /f UEFI >>%said% 2>&1 || goto failed
del %said%
wpeutil reboot
goto wait
:look
if "%~2"=="Index " set "index=%~3"
if "%~2"=="Name " if not defined found if "%~3"==" %~1" set "found=%index: =%"
exit /b
:other
find "Name :" X:\editions.txt >>%said%
echo The disc does not have the edition that is needed>>%said%
goto failed
:language
find "Default" X:\edition.txt >>%said%
echo The disc is not in @language@>>%said%
goto failed
:copy
find "rror" X:\applied.txt >>%said%
find "0x" X:\windows\Logs\DISM\dism.log >>%said%
:failed
echo installation: failed>>%said%
:end
wpeutil shutdown
:wait
rem Without this, the installer would go on.
ping -n 600 127.0.0.1 >nul
goto wait
