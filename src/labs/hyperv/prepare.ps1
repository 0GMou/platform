# Prepares Hyper-V for the labs, as administrator. It ends with 0 if everything was ready, 3 if the learner
# has to sign out, 4 if the computer has to restart, 5 if it has to restart and the learner is new in the
# group, and with the code of the error if it has not been possible. With $leaves, it only takes the
# learner out of the group.
$ErrorActionPreference = 'Stop'
# Windows also looks for commands in a folder that any program of the learner can change.
$env:PSModulePath = "$PSHOME\Modules"

try {
    # Who gives the permission can be another person: the learner is who has the desktop.
    $session = (Get-Process -Id $PID).SessionId
    $desktop = Get-CimInstance Win32_Process -Filter "Name = 'explorer.exe' AND SessionId = $session" |
        Select-Object -First 1
    $learner = if ($desktop) {
        (Invoke-CimMethod -InputObject $desktop -MethodName GetOwnerSid).Sid
    } else {
        [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    }
    # The administrators of Hyper-V, whatever the language of Windows is.
    $group = 'S-1-5-32-578'
    if ($leaves) {
        try { Remove-LocalGroupMember -SID $group -Member $learner }
        catch [Microsoft.PowerShell.Commands.MemberNotFoundException] { }
        exit 0
    }

    $result = 0
    $feature = Get-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V
    if ($feature.State -ne 'Enabled') {
        $null = Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All -NoRestart
        $result = 4
    }
    try {
        Add-LocalGroupMember -SID $group -Member $learner
        $result = if ($result -eq 0) { 3 } else { 5 }
    } catch [Microsoft.PowerShell.Commands.MemberExistsException] {
        # The learner could already use it.
    }
    exit $result
} catch {
    exit $(if ($_.Exception.HResult) { $_.Exception.HResult } else { 1 })
}
