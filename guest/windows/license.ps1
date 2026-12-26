# Says when an evaluation ends, which depends on whether it has been activated. The others have no end.
$ErrorActionPreference = 'Stop'
$license = Get-CimInstance SoftwareLicensingProduct -Filter "ApplicationID='55c92734-d682-4d71-983e-d6ec3f16059f' AND PartialProductKey IS NOT NULL" | Select-Object -First 1
if ($license.ProductKeyChannel -notlike '*EVAL*') { exit 0 }
$end = $null
if ($license.EvaluationEndDate.Year -gt 2000) { $end = $license.EvaluationEndDate }
elseif ($license.GracePeriodRemaining) { $end = (Get-Date).AddMinutes($license.GracePeriodRemaining) }
# A client has no time without activating, so it has already ended.
elseif ($license.LicenseStatus -ne 1) { $end = Get-Date }
if ($end) { ([DateTimeOffset]$end).ToUnixTimeSeconds() }
exit 0
