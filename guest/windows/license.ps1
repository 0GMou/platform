# Says when an evaluation ends, which depends on whether it has been activated. The others have no end.
$ErrorActionPreference = 'Stop'
function Find-License { Get-CimInstance SoftwareLicensingProduct -Filter "ApplicationID='55c92734-d682-4d71-983e-d6ec3f16059f' AND PartialProductKey IS NOT NULL" | Select-Object -First 1 }
$license = Find-License
if ($license.ProductKeyChannel -notlike '*EVAL*') { exit 0 }
if ($env:INTERNET -eq 'yes' -and $license.LicenseStatus -ne 1) {
    # Windows would do it by itself, but later. It has its own key and only asks its maker.
    try { Invoke-CimMethod -InputObject $license -MethodName Activate | Out-Null } catch { [Console]::Error.WriteLine($_.Exception.Message) }
    $license = Find-License
}
$end = $null
if ($license.EvaluationEndDate.Year -gt 2000) { $end = $license.EvaluationEndDate }
elseif ($license.GracePeriodRemaining) { $end = (Get-Date).AddMinutes($license.GracePeriodRemaining) }
# A client has no time without activating, so it has already ended.
elseif ($license.LicenseStatus -ne 1) { $end = Get-Date }
if ($end) { ([DateTimeOffset]$end).ToUnixTimeSeconds() }
exit 0
