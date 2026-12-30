# Tries in this computer what the machines with Windows have inside. It leaves users and a service in it, so
# it is only for one that will be thrown away, and it has to be told so.
param([switch]$Disposable)
$ErrorActionPreference = 'Stop'
if (-not $Disposable) { throw 'It leaves an administrator in this computer. Use -Disposable only in one that will be thrown away.' }
$guest = Join-Path $PSScriptRoot '..\guest\windows' -Resolve
$disc = New-Item "$env:TEMP\disc" -ItemType Directory -Force
$folder = "$env:ProgramData\trial"
$password = "K1a-$([guid]::NewGuid().ToString('N'))"
$failures = 0
function Expect($what, $condition) {
    if ($condition) { Write-Host "ok      $what" } else { Write-Host "FAILED  $what"; $script:failures++ }
}

foreach ($file in Get-ChildItem $guest -Filter *.ps1) {
    $problems = $null
    [Management.Automation.Language.Parser]::ParseFile($file.FullName, [ref]$null, [ref]$problems) | Out-Null
    Expect "$($file.Name) is well written" (-not $problems)
}
foreach ($file in Get-ChildItem $guest -Filter *.xml) { Expect "$($file.Name) is well written" ([xml](Get-Content $file.FullName -Raw)) }

# Which system of the disc is installed, up to where the disk would be changed.
$sources = New-Item 'C:\sources' -ItemType Directory -Force
$content = New-Item "$env:TEMP\content" -ItemType Directory -Force
Set-Content "$content\a.txt" 'a'
dism.exe /Quiet /Capture-Image "/ImageFile:$sources\install.wim" "/CaptureDir:$content" '/Name:Windows Trial Home'
dism.exe /Quiet /Append-Image "/ImageFile:$sources\install.wim" "/CaptureDir:$content" '/Name:Windows Trial Pro (Desktop Experience)'
# As the application writes it.
$command = (Get-Content "$guest\install.cmd") -join "`r`n"
# Only the choice: neither the disk nor the end.
$command = $command -replace '(?m)^diskpart.*', '' -replace '(?m)^dism .*/Index:.*(\r?\n)', "echo [%found%]`$1exit /b`$1"
$command = $command.Replace('S:\said.txt', "$disc\said.txt").Replace('X:\', "$disc\").Replace('wpeutil shutdown', 'exit /b')
function Choose($editions) {
    Set-Content "$disc\choice.cmd" $command.Replace('@editions@', $editions)
    cmd.exe /c "$disc\choice.cmd"
}
Expect 'the edition is the first one that the disc has' ((Choose '"Windows Trial Pro Evaluation (Desktop Experience)" "Windows Trial Pro (Desktop Experience)" "Windows Trial Home"') -contains '[2]')
Choose '"Windows Trial Education"' | Out-Null
$said = Get-Content "$disc\said.txt" -Raw
Write-Host $said
Expect 'what is wrong is said' ($said -match 'Trial Home' -and $said -match 'does not have' -and $said -match 'installation: failed')

New-LocalUser learner -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
Add-LocalGroupMember -SID S-1-5-32-544 -Member learner
ssh-keygen -q -t ed25519 -N '""' -f "$disc\host_key"
ssh-keygen -q -t ed25519 -N '""' -f "$disc\learner_key"
Copy-Item "$disc\learner_key.pub" "$disc\authorized_keys"
# The one that the application has inside, which is left there when it is made.
$made = Get-ChildItem (Join-Path $PSScriptRoot '..\target') -Recurse -File -Filter guest-windows-x86-64 | Sort-Object LastWriteTime | Select-Object -Last 1
Copy-Item $made.FullName "$disc\agent.exe"
@{ name = 'trial'; secret = 'secret'; 'agent-port' = 1000; 'access-port' = 1022 } | ConvertTo-Json | Set-Content "$disc\agent.json"
Set-Content "$disc\start.ps1" (Get-Content "$guest\start.ps1" -Raw).Replace('@name@', 'trial')
Set-Content "$disc\sshd_config" @"
Port 1022
ListenAddress 127.0.0.1
HostKey __PROGRAMDATA__/trial/host_key
AuthorizedKeysFile none
PasswordAuthentication yes
KbdInteractiveAuthentication no
PidFile none
Subsystem sftp sftp-server.exe
Match User learner,*\learner
  AuthorizedKeysFile __PROGRAMDATA__/trial/authorized_keys
"@
# The same one that the application downloads.
$source = Get-Content (Join-Path $PSScriptRoot '..\src\labs\windows.rs') -Raw
$server = [regex]::Match($source, 'const SERVER: &str = "([^"]+)"').Groups[1].Value
$checksum = [regex]::Match($source, 'const SERVER_CHECKSUM: &str = "([^"]+)"').Groups[1].Value
curl.exe -sSfLo "$disc\ssh.zip" $server
Expect 'the program to enter is the expected one' ((Get-FileHash "$disc\ssh.zip").Hash -eq $checksum)

powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$disc\start.ps1"
if (Test-Path "$folder\start.log") { Get-Content "$folder\start.log" }
Expect 'the program is in its place' (Test-Path "$folder\agent.exe")
Start-Service trial-agent -ErrorAction Continue
Start-Sleep 5
Expect 'the service goes on' ((Get-Service trial-agent).Status -eq 'Running')
if (Test-Path "$folder\agent.log") { Get-Content "$folder\agent.log" }
Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = (Get-Date).AddMinutes(-2); Level = 2 } -ErrorAction SilentlyContinue | Select-Object -First 3 | Format-List Message

# What the application would ask it, without the channel.
$ask = "`"$folder\agent.exe`" ask < `"$disc\asked`" > `"$disc\answered`""
function Write-Asked($requests) {
    $lines = $requests | ForEach-Object { ($_ | ConvertTo-Json -Compress -Depth 5) + "`n" }
    [IO.File]::WriteAllText("$disc\asked", -join $lines)
}
function Read-Answered {
    foreach ($said in Get-Content "$disc\answered" -Encoding UTF8) {
        Write-Host "        $($said.Substring(0, [Math]::Min(600, $said.Length)))"
        $said | ConvertFrom-Json
    }
}
function Ask($request, $content = '') {
    if ($content) { $request.content = $content }
    Write-Asked $request
    cmd.exe /c "`"$ask`""
    Read-Answered
}
$found = Ask @{ do = 'run'; command = "'ñandú'"; timeout = 60 }
Expect 'a command says what it writes' ($found.code -eq 0 -and $found.output.Trim() -eq 'ñandú')
Expect 'a wrong order fails' ((Ask @{ do = 'run'; command = 'Get-Item C:\nothing'; timeout = 60 }).code -eq 1)
Expect 'a program says how it ends' ((Ask @{ do = 'run'; command = 'cmd /c exit 7'; timeout = 60 }).code -eq 7)
$found = Ask @{ do = 'script'; timeout = 60 } "`$ErrorActionPreference = 'Stop'; Get-NetAdapter nothing; 'after'"
Expect 'a script stops with the errors of the modules too' ($found.code -eq 1 -and $found.output -notlike '*after*')
$found = Ask @{ do = 'script'; timeout = 60; environment = @{ WHO = 'x y' } } 'Write-Output $env:WHO; exit 3'
Expect 'a script receives its values' ($found.code -eq 3 -and $found.output.Trim() -eq 'x y')
$policies = New-Item 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\PowerShell' -Force
Set-ItemProperty $policies.PSPath EnableScripts 0
Expect 'a policy that forbids the scripts does not end the checks' ((Ask @{ do = 'run'; command = '6 * 7'; timeout = 60 }).output.Trim() -eq '42')
Remove-ItemProperty $policies.PSPath EnableScripts
$start = Get-Date
$found = Ask @{ do = 'run'; command = 'Start-Sleep 60'; timeout = 3 }
Expect 'what takes too long is ended' (((Get-Date) - $start).TotalSeconds -lt 20)
Expect 'a local group exists' ((Ask @{ do = 'group'; name = 'Users' }).exists)
$found = Ask @{ do = 'user'; name = 'learner' }
Expect 'a user has its groups' ($found.exists -and $found.groups -contains 'Administrators')
Expect 'another one does not exist' (-not (Ask @{ do = 'user'; name = 'nobody' }).exists)
$found = Ask @{ do = 'service'; name = 'EventLog' }
Expect 'a service runs' ($found.running -eq 'active' -and $found.enabled -eq 'enabled')
Expect 'a port is open' ((Ask @{ do = 'port'; port = 1022; protocol = 'tcp' }).open)
Expect 'a port is reached' ((Ask @{ do = 'reach'; address = '127.0.0.1'; port = 1022 }).open)
Expect 'a port is not reached' (-not (Ask @{ do = 'reach'; address = '127.0.0.1'; port = 9 }).open)
Ask @{ do = 'write'; path = 'C:\Archive\a.txt' } 'text' | Out-Null
$found = Ask @{ do = 'file'; path = 'C:\Archive\a.txt'; content = $true }
Expect 'a file is written and read' ($found.type -eq 'file' -and $found.content -eq 'text')
Expect 'there is memory' ((Ask @{ do = 'memory' })."available-mib" -gt 100)
Expect 'the disk is written' (-not (Ask @{ do = 'sync' }).error)

# As the service would: what is done as the learner needs the rights of the system.
function Ask-System($requests) {
    Write-Asked $requests
    $action = New-ScheduledTaskAction -Execute cmd.exe -Argument "/c `"$ask`""
    Remove-Item "$disc\answered" -ErrorAction SilentlyContinue
    Register-ScheduledTask trial -Action $action -User SYSTEM -RunLevel Highest -Force | Out-Null
    Start-ScheduledTask trial
    Start-Sleep 2
    while ((Get-ScheduledTask trial).State -eq 'Running') { Start-Sleep 1 }
    Read-Answered
}
$asked = 'New-LocalGroup', 'ping', 'useradd', 'hostname'
$found = @(Ask-System @(
    @{ do = 'run'; command = 'whoami; $env:USERPROFILE'; timeout = 60; user = 'learner'; password = $password },
    @{ do = 'run'; command = 'whoami; $env:USERPROFILE'; timeout = 60; user = 'learner'; password = 'another one' },
    @{ do = 'record'; programs = $asked }))
Expect 'it runs as the learner' ($found[0].output -match '\\learner\s+C:\\Users\\learner')
Expect 'it does although their password has changed' ($found[1].output -match '\\learner\s+C:\\Users\\learner')
Expect 'the programs are recorded' (-not $found[2].error)
# One more that is not right would lock the account, and it has to be used without that. With as many as it
# already has, some versions take it as locked before anyone tries.
$failed = ([adsi]'WinNT://./learner,user').BadPasswordAttempts.Value
net.exe accounts "/lockoutthreshold:$($failed + 1)" | Out-Null
$found = @(Ask-System @(, @{ do = 'run'; command = 'whoami'; timeout = 60; user = 'learner'; password = 'another one' }))
$is_locked = ([adsi]'WinNT://./learner,user').IsAccountLocked
Expect 'it does without locking the account' ($found[0].output -match '\\learner' -and -not $is_locked)
net.exe accounts /lockoutthreshold:0 | Out-Null

$ssh = "$folder\ssh\ssh.exe"
$options = '-o', 'StrictHostKeyChecking=no', '-o', 'UserKnownHostsFile=NUL', '-p', '1022'
$ErrorActionPreference = 'Continue'
$said = & $ssh -i "$disc\learner_key" @options -o BatchMode=yes learner@127.0.0.1 'whoami; New-LocalGroup Archivists -Description trial | Out-Null; ping -n 1 127.0.0.1 | Out-Null' 2>&1
Write-Host "        $said"
Expect 'the learner enters with their key' ("$said" -match 'learner')
# There is no log if nothing has gone wrong.
$log = if (Test-Path "$folder\agent.log") { Get-Content "$folder\agent.log" }
Expect 'what a domain said before is forgotten' ("$log" -notmatch 'not forgotten')
# Neither what is checked as the learner nor their tasks are asked for by them.
$ran = Ask-System @(, @{ do = 'run'; command = 'hostname'; timeout = 60; user = 'learner'; password = $password })
$action = New-ScheduledTaskAction -Execute cmd.exe -Argument '/c hostname'
Register-ScheduledTask own -Action $action -User learner -Password $password -Force | Out-Null
Start-ScheduledTask own
Start-Sleep 2
while ((Get-ScheduledTask own).State -eq 'Running') { Start-Sleep 1 }
Expect 'a task of the learner runs' ($ran.code -eq 0 -and (Get-ScheduledTaskInfo own).LastTaskResult -eq 0)
$found = @(Ask-System @(, @{ do = 'procedure'; programs = $asked }))
$programs = $found[0].used | ForEach-Object program
Expect 'the record has the programs and the orders' ($programs -contains 'New-LocalGroup' -and $programs -contains 'ping')
Expect 'the record only has what the learner asks for' ($programs -and $programs -notcontains 'hostname')
Expect 'the record is whole' (-not $found[0].error -and -not $found[0].gap)
auditpol.exe /set '/subcategory:{0CCE922B-69AE-11D9-BED3-505054503030}' /failure:enable | Out-Null
$found = @(Ask-System @(, @{ do = 'procedure'; programs = $asked }))
Expect 'it still is when more things are written' (-not $found[0].error -and -not $found[0].gap)
auditpol.exe /clear /y | Out-Null
# The first question notices it, and the second one that it has been noticed although it is on again.
$found = @(Ask-System @(@{ do = 'procedure'; programs = $asked }, @{ do = 'procedure'; programs = $asked }))
Expect 'it says that the audit was turned off' ($found[0].gap -eq 'audit' -and $found[1].gap -eq 'audit')
$found = @(Ask-System @(@{ do = 'record'; programs = $asked }, @{ do = 'procedure'; programs = $asked }))
Expect 'a new record is whole again' (-not $found[1].error -and -not $found[1].gap)
wevtutil.exe cl Security
$found = @(Ask-System @(, @{ do = 'procedure'; programs = $asked }))
Expect 'it says that a log was cleared' ($found[0].gap -eq 'log')

$env:SETTINGS = @{ learner = 'learner'; admin = $false; cards = @() } | ConvertTo-Json
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$guest\settle.ps1"
Expect 'the machine is left as asked' ($LASTEXITCODE -eq 0)
$said = powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$guest\license.ps1"
Expect 'it says when it ends, or nothing' ($LASTEXITCODE -eq 0 -and "$said" -match '^\d*$')
Get-CimInstance SoftwareLicensingProduct -Filter 'PartialProductKey IS NOT NULL' | Format-List Name, ProductKeyChannel, LicenseStatus, GracePeriodRemaining, EvaluationEndDate
Expect 'the learner is not an administrator' (-not (Get-LocalGroupMember -SID S-1-5-32-544 | Where-Object Name -like '*\learner'))
if (Test-Path "$folder\agent.log") { Get-Content "$folder\agent.log" }
Write-Host "Failures: $failures"
exit $failures
