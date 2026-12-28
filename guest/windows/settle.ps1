# Waits until the first start has ended and leaves the machine as the certification describes it.
$ErrorActionPreference = 'Stop'
$settings = ConvertFrom-Json $env:SETTINGS
# What the first start could not leave ready would only be seen when the learner tries to enter.
$failure = "$env:ProgramData\$($settings.folder)\start.log"
if (Test-Path $failure) { throw (Get-Content $failure -Raw) }
$state = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Setup\State'
while ((Get-ItemProperty $state).ImageState -ne 'IMAGE_STATE_COMPLETE' -or (Get-ItemProperty 'HKLM:\SYSTEM\Setup').OOBEInProgress) { Start-Sleep 1 }
while (-not (Get-LocalUser $settings.learner -ErrorAction SilentlyContinue)) { Start-Sleep 1 }
# The welcome of a client goes on after that. With internet it would update the machine and restart it.
while ((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE').LaunchUserOOBE) { Start-Sleep 1 }
# They have the password of the machine.
Remove-Item "$env:windir\Panther\unattend.xml", "$env:windir\Panther\unattend-original.xml" -Force -ErrorAction SilentlyContinue

$own = Get-LocalUser | Where-Object { $_.Name -eq $settings.learner -or $_.SID.Value -like 'S-1-5-21-*-500' }
$own | Set-LocalUser -PasswordNeverExpires $true
if (-not $settings.admin) {
    Remove-LocalGroupMember -SID 'S-1-5-32-544' -Member $settings.learner
    # Everyone who can enter in front of the machine is in this one.
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $settings.learner -ErrorAction SilentlyContinue
}

# A network without a way out is not of the street: Windows would close everything in it.
$unknown = 'HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows NT\CurrentVersion\NetworkList\Signatures\010103000F0000F0010000000F0000F0C967A3643C3AD745950DA7859209176EF5B87C875FA20DF21951640E807D7C24'
[Microsoft.Win32.Registry]::SetValue($unknown, 'Category', 1)
# Nor does it ask what each one is.
[Microsoft.Win32.Registry]::LocalMachine.CreateSubKey('SYSTEM\CurrentControlSet\Control\Network\NewNetworkWindowOff') | Out-Null
# They were off so that the first start did not look for updates. After a restart they are not present, instead
# of disabled.
Get-NetAdapter | Where-Object AdminStatus -eq 'Down' | Enable-NetAdapter
foreach ($card in $settings.cards) {
    # They can take a while to appear.
    while (-not ($found = Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.MacAddress.Replace('-', '') -eq $card.hardware })) { Start-Sleep 1 }
    if ($found.Name -ne $card.name) { $found | Rename-NetAdapter -NewName $card.name }
    # Whoever looks for a machine by its name has to find it in the network of the lab.
    if ($card.name -eq 'internet') { Set-DnsClient -InterfaceIndex $found.ifIndex -RegisterThisConnectionsAddress $false }
    if ($card.address) {
        $address, $size = $card.address.Split('/')
        # By its number: what was found still has the name of before.
        $way = if ($card.router) { @{ DefaultGateway = $card.router } } else { @{} }
        New-NetIPAddress -InterfaceIndex $found.ifIndex -IPAddress $address -PrefixLength $size @way | Out-Null
        if ($card.names) { Set-DnsClientServerAddress -InterfaceIndex $found.ifIndex -ServerAddresses $card.names }
    }
}

powercfg.exe /change monitor-timeout-ac 0
powercfg.exe /change standby-timeout-ac 0
# It would restart the machine in the middle of an exercise.
$updates = 'HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU'
[Microsoft.Win32.Registry]::SetValue($updates, 'NoAutoUpdate', 1)

# The disk of the machine can be larger than that of the image. Less than this is not added.
$size = Get-PartitionSupportedSize -DriveLetter C
if ($size.SizeMax - (Get-Partition -DriveLetter C).Size -ge 1MB) { Resize-Partition -DriveLetter C -Size $size.SizeMax }
exit 0
