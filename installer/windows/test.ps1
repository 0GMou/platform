# Installs the application, changes it while it is open and uninstalls it. It changes this computer, so
# it is for those of the CI.
param(
    [Parameter(Mandatory)][string]$Setup,
    # The one that takes its place.
    [Parameter(Mandatory)][string]$Next
)
$ErrorActionPreference = 'Stop'

$brand = Get-Content "$PSScriptRoot\..\..\brand\brand.json" -Raw | ConvertFrom-Json
$folder = Join-Path $env:ProgramFiles $brand.name
$program = Join-Path $folder 'platform.exe'
$data = Join-Path $env:LOCALAPPDATA $brand.identifier
$link = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\$($brand.name).lnk"
$log = Join-Path $env:RUNNER_TEMP 'setup.log'
$right = 0
$failed = 1603

function Assert($condition, $text) {
    if (-not $condition) {
        if (Test-Path $log) { Get-Content $log -Tail 150 | Write-Host }
        throw $text
    }
    Write-Host "Right: $text"
}

function Invoke-Setup($what, $file, $look = '/quiet') {
    $file = Resolve-Path $file
    $run = Start-Process msiexec.exe $what, "`"$file`"", $look, '/norestart', '/log', "`"$log`"" -PassThru
    if (-not $run.WaitForExit(300000)) {
        $run.Kill()
        Assert $false 'the installer ends'
    }
    $run.ExitCode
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

function Find-Installed {
    @(Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq $brand.name })
}

Assert ((Invoke-Setup '/i' $Setup) -eq $right) 'it is installed'
Assert ((Get-Item $program).VersionInfo.ProductName -eq $brand.name) 'the program says its name'
Assert ((Test-Path "$folder\dependency-licenses.txt") -and (Test-Path "$folder\rust-licenses.html")) 'the licenses are with it'
Assert ((New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath -eq $program) 'it is in the start menu'
Assert (-not (Get-Process platform -ErrorAction Ignore)) 'it does not open if nobody is looking'
$others = (Get-Acl $folder).Access | Where-Object {
    $_.IdentityReference -match 'Users|Everyone' -and $_.FileSystemRights -match 'Write|Modify|FullControl'
}
Assert (-not $others) 'only an administrator can change it'

# As the previous version when it is still turning off labs of other computers: nobody can close it.
$busy = Start-Process $program '--no-browser', '--folder', "`"$env:RUNNER_TEMP\busy`"" -PassThru
$run = Open-Program
Assert ((Invoke-Setup '/i' $Next) -eq $right) 'another version is installed while it is open'
Assert ($run.WaitForExit(30000) -and $run.ExitCode -eq 0) 'the one that was open has closed itself'
Assert (-not $busy.HasExited) 'the one that is busy goes on'
Assert (@(Find-Installed).Count -eq 1) 'there is only one installed'
Assert (Test-Path $program) 'the program is there'

# With someone looking it asks, and no other window can cover it: neither that of the installer nor that of Settings.
Add-Type -Namespace Windows -Name Desktop -MemberDefinition '
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string kind, string title);
[DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr window, int what);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint what, IntPtr button, IntPtr its);'
$look, $above = -20, 8
$command, $cancel = 0x111, 2
# Both have the same title, and the search begins by the one above.
$run = Start-Process msiexec.exe '/x', "`"$(Resolve-Path $Next)`"", '/qb-' -PassThru
Wait-For {
    $script:question = [Windows.Desktop]::FindWindow('#32770', $brand.name)
    [Windows.Desktop]::GetWindowLong($question, $look) -band $above
} 'what it asks is above the other windows'
Write-Host 'Right: what it asks is above the other windows'
$null = [Windows.Desktop]::PostMessageW($question, $command, $cancel, 0)
Assert ($run.WaitForExit(30000) -and $run.ExitCode -eq $failed) 'it is not uninstalled if the learner cancels'
Assert (Test-Path $program) 'the program is there after cancelling'
Remove-Item "HKCU:\Software\$($brand.identifier)"

$run = Open-Program
$null = New-Item "$data\labs\one" -ItemType Directory
Assert ((Invoke-Setup '/x' $Next) -eq $failed) 'it is not uninstalled while there are labs'
Assert ($run.WaitForExit(30000)) 'it closes to look at them'
Assert (Test-Path $program) 'the program is still there'
Remove-Item "$data\labs\one"

# As when it is tried again in the same second in which it was refused, whichever it is.
$answers = "HKCU:\Software\$($brand.identifier)"
$written, $plain = 'M/d/yyyy H:mm:ss', [cultureinfo]::InvariantCulture
$refused = [datetime]::ParseExact(@((Get-Item $answers).Property)[-1], $written, $plain)
foreach ($second in 1..60) {
    $null = New-ItemProperty $answers $refused.AddSeconds($second).ToString($written, $plain) -Value 'refused'
}
Assert ((Invoke-Setup '/x' $Next) -eq $right) 'it is uninstalled'
Remove-Item $answers
Assert (-not (Test-Path $program)) 'the program is deleted'
Assert (-not (Test-Path $link)) 'it is not in the start menu'
Assert (-not (Find-Installed)) 'Windows does not know it anymore'
Assert (Test-Path "$data\data") 'the data stays'

Assert (-not $busy.HasExited) 'the one that is busy still goes on'
Stop-Process $busy

# As when a file is damaged, or something of Windows does not let the program start.
function Break-Program { Set-Content $program 'damaged' }
function Test-Program { (Get-Item $program).VersionInfo.ProductName -eq $brand.name }
Assert ((Invoke-Setup '/i' $Setup) -eq $right) 'it is installed again'
Break-Program
Assert ((Invoke-Setup '/i' $Setup) -eq $right) 'its installer is opened with a program that cannot start'
Assert (Test-Program) 'its files are put back'
Break-Program
Assert ((Invoke-Setup '/i' $Next) -eq $right) 'another version takes the place of a program that cannot start'
Assert (Test-Program) 'the other version is right'
Break-Program
Assert ((Invoke-Setup '/x' $Next) -eq $right) 'a program that cannot start is uninstalled'
Assert (-not (Test-Path $program)) 'the one that could not start is deleted'

# With its window, as anyone installs it.
Assert ((Invoke-Setup '/i' $Setup '/qf') -eq $right) 'it is installed with a double click'
Wait-For { Test-Path "$data\address" } 'it opens when it ends'
Write-Host 'Right: it opens when it ends'
$first = Get-Process platform
Assert ((Invoke-Setup '/i' $Next '/qf') -eq $right) 'another version is installed on top with a double click'
Assert $first.HasExited 'the one that was open has closed itself then too'
Assert (@(Find-Installed).Count -eq 1) 'there is only one installed then too'
Wait-For { Test-Path "$data\address" } 'the new one opens'
Start-Process $program '--close' -Wait
Assert ((Invoke-Setup '/i' $Setup '/passive') -eq $right) 'it is installed with a bar and without questions'
Assert (-not (Get-Process platform -ErrorAction Ignore)) 'it does not open if nobody can answer'

# These computers have Hyper-V, and their user may already be in the group.
$run = Start-Process $program '--prepare-hyper-v' -Wait -PassThru
Assert ($run.ExitCode -in 0, 3) "Hyper-V is prepared: $($run.ExitCode)"
$learner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$members = ([ADSI]"WinNT://./$((Get-LocalGroup -SID S-1-5-32-578).Name),group").Invoke('Members') | ForEach-Object {
    $sid = $_.GetType().InvokeMember('objectSid', 'GetProperty', $null, $_, $null)
    [Security.Principal.SecurityIdentifier]::new($sid, 0).Value
}
Assert ($learner -in $members) 'the learner can use Hyper-V'
Assert ((Invoke-Setup '/x' $Setup) -eq $right) 'it is uninstalled again'
