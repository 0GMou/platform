# Waits until the first start has ended and leaves the machine as the certification describes it.
$ErrorActionPreference = 'Stop'
$settings = ConvertFrom-Json $env:SETTINGS
$state = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Setup\State'
while ((Get-ItemProperty $state).ImageState -ne 'IMAGE_STATE_COMPLETE' -or (Get-ItemProperty 'HKLM:\SYSTEM\Setup').OOBEInProgress) { Start-Sleep 1 }
while (-not (Get-LocalUser $settings.learner -ErrorAction SilentlyContinue)) { Start-Sleep 1 }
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
$unknown = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\CurrentVersion\NetworkList\Signatures\010103000F0000F0010000000F0000F0C967A3643C3AD745950DA7859209176EF5B87C875FA20DF21951640E807D7C24'
New-Item $unknown -Force | Out-Null
Set-ItemProperty $unknown Category 1
# Nor does it ask what each one is.
New-Item 'HKLM:\SYSTEM\CurrentControlSet\Control\Network\NewNetworkWindowOff' -Force | Out-Null
foreach ($card in $settings.cards) {
    # They can take a while to appear.
    while (-not ($found = Get-NetAdapter | Where-Object { $_.MacAddress.Replace('-', '') -eq $card.hardware })) { Start-Sleep 1 }
    if ($found.Name -ne $card.name) { $found | Rename-NetAdapter -NewName $card.name }
    if ($card.address) {
        $address, $size = $card.address.Split('/')
        $found | New-NetIPAddress -IPAddress $address -PrefixLength $size | Out-Null
    }
}

powercfg.exe /change monitor-timeout-ac 0
powercfg.exe /change standby-timeout-ac 0
# It would restart the machine in the middle of an exercise.
$updates = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU'
New-Item $updates -Force | Out-Null
Set-ItemProperty $updates NoAutoUpdate 1

# The disk of the machine can be larger than that of the image.
$size = Get-PartitionSupportedSize -DriveLetter C
if ((Get-Partition -DriveLetter C).Size -lt $size.SizeMax) { Resize-Partition -DriveLetter C -Size $size.SizeMax }

# When an evaluation ends, which depends on whether it has been activated. The others have no end.
$license = Get-CimInstance SoftwareLicensingProduct -Filter "ApplicationID='55c92734-d682-4d71-983e-d6ec3f16059f' AND PartialProductKey IS NOT NULL" | Select-Object -First 1
$end = $null
if ($license.ProductKeyChannel -like '*EVAL*') {
    if ($license.EvaluationEndDate.Year -gt 2000) { $end = $license.EvaluationEndDate }
    elseif ($license.GracePeriodRemaining) { $end = (Get-Date).AddMinutes($license.GracePeriodRemaining) }
}
if ($end) { ([DateTimeOffset]$end).ToUnixTimeSeconds() }
exit 0
