# Installs the application, changes it while it is open and uninstalls it. It changes this computer, so
# it is for those of the CI.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

$brand = Get-Content "$PSScriptRoot\..\..\brand\brand.json" -Raw | ConvertFrom-Json
$folder = Join-Path $env:ProgramFiles $brand.name
$program = Join-Path $folder 'platform.exe'
$data = Join-Path $env:LOCALAPPDATA $brand.identifier
$link = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\$($brand.name).lnk"
$log = Join-Path $env:RUNNER_TEMP 'setup.log'

function Assert($condition, $text) {
    if (-not $condition) {
        if (Test-Path $log) { Get-Content $log -Tail 60 | Write-Host }
        throw $text
    }
    Write-Host "Right: $text"
}

function Invoke-Setup($file, $arguments) {
    $quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$log`""
    (Start-Process $file ($quiet + $arguments) -Wait -PassThru).ExitCode
}

function Wait-For($condition, $text) {
    foreach ($try in 1..150) {
        if (& $condition) { return }
        Start-Sleep -Milliseconds 200
    }
    Assert $false $text
}

function Open-Program {
    $run = Start-Process $program '--no-browser' -PassThru
    Wait-For { Test-Path "$data\address" } 'the application opens'
    $run
}

Assert ((Invoke-Setup $Setup '/TASKS=') -eq 0) 'it is installed'
Assert ((Get-Item $program).VersionInfo.ProductName -eq $brand.name) 'the program says its name'
Assert (Test-Path $link) 'it is in the start menu'
$others = (Get-Acl $folder).Access | Where-Object {
    $_.IdentityReference -match 'Users|Everyone' -and $_.FileSystemRights -match 'Write|Modify|FullControl'
}
Assert (-not $others) 'only an administrator can change it'

$run = Open-Program
Assert ((Invoke-Setup $Setup '/TASKS=') -eq 0) 'it is installed again while it is open'
Assert ($run.WaitForExit(30000) -and $run.ExitCode -eq 0) 'the one that was open has closed itself'

$run = Open-Program
$uninstaller = Join-Path $folder 'unins000.exe'
Assert ((Invoke-Setup $uninstaller) -ne 0) 'it is not uninstalled while it is open'
Start-Process $program '--close' -Wait
Assert ($run.WaitForExit(30000)) 'it closes'

$null = New-Item "$data\labs\one" -ItemType Directory
Assert ((Invoke-Setup $uninstaller) -ne 0) 'it is not uninstalled while there are labs'
Assert (Test-Path $program) 'the program is still there'
Remove-Item "$data\labs\one"

# These computers have Hyper-V, and their user may already be in the group.
Assert ((Invoke-Setup $Setup '/TASKS=hyperv') -eq 0) 'it is installed with Hyper-V'
$result = Select-String 'Hyper-V: (\d)' $log
Assert ($result) 'Hyper-V is prepared'
Write-Host $result.Line
$learner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$members = ([ADSI]"WinNT://./$((Get-LocalGroup -SID S-1-5-32-578).Name),group").Invoke('Members') | ForEach-Object {
    $sid = $_.GetType().InvokeMember('objectSid', 'GetProperty', $null, $_, $null)
    [Security.Principal.SecurityIdentifier]::new($sid, 0).Value
}
Assert ($learner -in $members) 'the learner can use Hyper-V'

Assert ((Invoke-Setup $uninstaller) -eq 0) 'it is uninstalled'
Wait-For { -not (Test-Path $folder) } 'its folder is deleted'
Assert (-not (Test-Path $link)) 'it is not in the start menu'
Assert (Test-Path "$data\data") 'the data stays'
