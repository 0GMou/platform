# Leaves the system that has just been installed ready to be copied, and says through the serial port how
# it goes. What the port loses is also left where install.cmd leaves what goes wrong.
$ErrorActionPreference = 'Stop'
$port = New-Object IO.Ports.SerialPort 'COM1'
$port.Open()
$said = New-Object Collections.Generic.List[string]
$said.Add('installation: said')
function Say($text) {
    $said.Add($text)
    try { $port.WriteLine($text) } catch { $said.Add($_.Exception.Message) }
}
Say 'installation: begun'
try {
    # Its disk would be encrypted by itself, and then no copy could start.
    # Creating the key with New-Item -Force would empty the one that some systems already have.
    [Microsoft.Win32.Registry]::SetValue('HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\BitLocker', 'PreventDeviceEncryption', 1)
    powercfg.exe /hibernate off
    # Kept only for this: the disc is not there while the system is sealed.
    $answers = "$env:windir\Temp\generalize.xml"
    Copy-Item "$PSScriptRoot\generalize.xml" $answers
    Get-Process sysprep -ErrorAction SilentlyContinue | Stop-Process -Force
    Say 'Sealing the system'
    $sysprep = "$env:windir\System32\Sysprep"
    Start-Process "$sysprep\sysprep.exe" "/generalize /oobe /quit /quiet /unattend:$answers" -Wait
    $state = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Setup\State').ImageState
    if ($state -ne 'IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE') {
        Get-Content "$sysprep\Panther\setuperr.log" -Tail 20 -ErrorAction SilentlyContinue | ForEach-Object { Say $_ }
        throw "It has not been sealed: $state"
    }
    # A new machine would read these ones instead of those of its disc.
    Remove-Item "$env:windir\Panther\unattend*.xml", "$env:windir\Panther\Unattend\*.xml", $answers -Force -ErrorAction SilentlyContinue
    Remove-ItemProperty 'HKLM:\SYSTEM\Setup' UnattendFile -ErrorAction SilentlyContinue
    # Whoever runs this keeps there how far it has gone, and it is still open when the machine turns off. With
    # half of it written, no copy could start, so it is deleted before anything reads it.
    $manager = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager'
    $files = @((Get-ItemProperty $manager).PendingFileRenameOperations | Where-Object { $null -ne $_ })
    Get-ChildItem "$env:windir\Panther\commandexec" -Force | ForEach-Object { $files += "\??\$($_.FullName)", '' }
    [Microsoft.Win32.Registry]::SetValue($manager.Replace('HKLM:', 'HKEY_LOCAL_MACHINE'), 'PendingFileRenameOperations', [string[]]$files, 'MultiString')
    Say 'installation: done'
} catch {
    Say $_.Exception.Message
    Say 'installation: failed'
}
try {
    mountvol.exe S: /S
    [IO.File]::WriteAllLines('S:\said.txt', $said)
    mountvol.exe S: /D
} catch { Say $_.Exception.Message }
$port.Close()
shutdown.exe /s /t 0
