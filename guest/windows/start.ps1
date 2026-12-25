# Runs in the first start of a machine, before it has any user: leaves in it the program that answers the
# application. A failure here would leave the machine starting again and again, so it is only written.
$ErrorActionPreference = 'Stop'
$folder = "$env:ProgramData\@name@"
New-Item $folder -ItemType Directory -Force | Out-Null
try {
    # The system and the administrators, by the identifiers that they have in every language.
    icacls.exe $folder /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    foreach ($name in 'agent.cs', 'agent.json') { [IO.File]::WriteAllBytes("$folder\$name", [IO.File]::ReadAllBytes("$PSScriptRoot\$name")) }
    if (Test-Path "$PSScriptRoot\ssh.zip") {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory("$PSScriptRoot\ssh.zip", "$folder\unpacked")
        Move-Item (Get-ChildItem "$folder\unpacked" -Directory)[0].FullName "$folder\ssh"
        Remove-Item "$folder\unpacked"
        # Its programs also run as whoever enters.
        icacls.exe "$folder\ssh" /grant '*S-1-5-11:(OI)(CI)RX' | Out-Null
        foreach ($name in 'host_key', 'authorized_keys', 'sshd_config') { [IO.File]::WriteAllBytes("$folder\$name", [IO.File]::ReadAllBytes("$PSScriptRoot\$name")) }
        New-Item 'HKLM:\SOFTWARE\OpenSSH' -Force | Out-Null
        Set-ItemProperty 'HKLM:\SOFTWARE\OpenSSH' DefaultShell "$env:windir\System32\WindowsPowerShell\v1.0\powershell.exe"
        New-Item "$env:ProgramData\ssh" -ItemType Directory -Force | Out-Null
    }
    $compiler = "$env:windir\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
    $said = & $compiler /nologo /optimize /target:exe "/out:$folder\agent.exe" /r:System.ServiceProcess.dll /r:System.Web.Extensions.dll /r:System.Core.dll "$folder\agent.cs"
    if ($LASTEXITCODE) { throw "$said" }
    New-Service '@name@-agent' "$folder\agent.exe" -DisplayName '@name@' -StartupType Automatic | Out-Null
    sc.exe failure '@name@-agent' reset= 0 actions= restart/1000 | Out-Null
    # The first session does not stop to ask what the learner thinks of the privacy.
    New-Item 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE' -Force | Out-Null
    Set-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE' DisablePrivacyExperience 1
} catch {
    Set-Content "$folder\start.log" ($_ | Out-String)
}
exit 0
