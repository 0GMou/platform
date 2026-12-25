# Installs the package of the Store as Windows would do it, does an exercise with it in Hyper-V and
# uninstalls it. It changes this computer, so it is for those of the CI.
param(
    [Parameter(Mandatory)][string]$Package,
    # Folder of the test catalog.
    [Parameter(Mandatory)][string]$Catalog
)
$ErrorActionPreference = 'Stop'

function Assert($condition, $text) {
    if (-not $condition) { throw "Wrong: $text" }
    Write-Host "Right: $text"
}

function Wait-For([scriptblock]$look, $text, $seconds = 60) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        $found = & $look
        if ($found) { return $found }
        Start-Sleep -Milliseconds 500
    }
    throw "Wrong: $text"
}

$brand = Get-Content "$PSScriptRoot\..\..\brand\brand.json" -Raw | ConvertFrom-Json
$data = Join-Path $env:USERPROFILE ".$($brand.identifier)"

# The Store signs it with its own certificate. Here it is one that only this computer trusts.
$signed = Join-Path $env:RUNNER_TEMP 'signed.msix'
Copy-Item $Package $signed
$certificate = New-SelfSignedCertificate -Type Custom -Subject 'CN=Test' -KeyUsage DigitalSignature `
    -CertStoreLocation Cert:\CurrentUser\My -TextExtension '2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}'
$store = [Security.Cryptography.X509Certificates.X509Store]::new('TrustedPeople', 'LocalMachine')
$store.Open('ReadWrite')
$store.Add($certificate)
$store.Close()
$tools = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" | Sort-Object FullName
& $tools[-1].FullName sign /fd SHA256 /sha1 $certificate.Thumbprint $signed
Assert (-not $LASTEXITCODE) 'it is signed'

# This module is only in the PowerShell of Windows.
powershell -NoProfile -Command "Add-AppxPackage '$signed'"
$family = powershell -NoProfile -Command "(Get-AppxPackage Test.Platform).PackageFamilyName"
Assert $family 'it is installed'
$program = "$env:LOCALAPPDATA\Microsoft\WindowsApps\$family\$($brand.identifier).exe"
Assert (Test-Path $program) 'it can be called by its name'

$run = Start-Process $program '--no-browser' -PassThru
$address = Wait-For { Get-Content "$data\address" -ErrorAction Ignore } 'it opens, and its data can be seen from outside'
$hidden = "$env:LOCALAPPDATA\Packages\$family\LocalCache\Local\$($brand.identifier)"
Assert (-not (Test-Path $hidden)) 'Windows has not hidden its data from other programs'

$base = $address.Split('/?')[0]
$null = Invoke-WebRequest $address -SessionVariable session
function Ask($method, $path, $body) {
    $content = if ($body) { @{ Body = $body | ConvertTo-Json; ContentType = 'application/json' } } else { @{} }
    Invoke-RestMethod "$base/api/$path" -Method $method -WebSession $session -Headers @{ Origin = $base } @content
}
Ask POST 'catalogs' @{ address = (Resolve-Path $Catalog).Path }
$key = Wait-For {
    $all = (Ask GET 'catalogs').certifications
    ($all | Where-Object { $_.id -eq 'single-server' }).key
} 'the catalog is read'
Ask POST "certifications/$key/install"
$exercise = "certifications/$key/exercises/create-group"
$null = Wait-For { try { Ask GET $exercise } catch {} } 'the certification is installed'
Ask POST $exercise @{}
$view = Wait-For {
    $view = Ask GET $exercise
    if ($view.problem) { throw ($view.problem | ConvertTo-Json -Depth 9) }
    if ($view.attempt -and -not $view.busy) { $view }
} 'the lab is made' 900
Assert ($view.lab.environment -eq 'hyper-v') 'the lab is in Hyper-V'
Ask POST "labs/$($view.lab.id)/grade"
$null = Wait-For {
    $view = Ask GET $exercise
    if ($view.problem) { throw ($view.problem | ConvertTo-Json -Depth 9) }
    $null -ne $view.attempt.points
} 'the exercise is graded' 300
Write-Host 'Right: an exercise is graded in Hyper-V'

Ask POST 'erase'
Assert ($run.WaitForExit(300000)) 'everything is erased'
$null = Wait-For { -not (Test-Path $data) } 'its folder is deleted'
Assert (-not (Get-VM "$($brand.identifier)*")) 'there are no machines left'
powershell -NoProfile -Command "Get-AppxPackage Test.Platform | Remove-AppxPackage"
Assert (-not (Test-Path $program)) 'it is uninstalled'
