# Deletes every lab at a fixed time, or when whoever tries them stops giving signs of life. It does not
# depend on anyone being there.
param(
    [Parameter(Mandatory)] [string] $Program,
    [Parameter(Mandatory)] [string] $Data,
    [Parameter(Mandatory)] [datetime] $Deadline,
    # File that whoever tries the labs touches while it goes on.
    [Parameter(Mandatory)] [string] $Beat,
    [int] $Silence = 30
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$record = "$Beat.log"
function Say($text) { Add-Content $record "$(Get-Date -Format s) $text" }

function Enter-Application {
    $entry = (Get-Content "$Data\address" -Raw).Trim()
    $null = Invoke-WebRequest $entry -UseBasicParsing -SessionVariable session -TimeoutSec 20
    $uri = [uri] $entry
    @{ Root = "http://$($uri.Authority)"; Session = $session }
}

function Open-Application {
    try { return Enter-Application } catch { Say "It does not answer, so it is opened: $_" }
    $null = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = "`"$Program`" --folder `"$Data`" --no-browser" }
    foreach ($try in 1..60) {
        Start-Sleep 5
        try { return Enter-Application } catch { }
    }
    throw 'It could not be opened.'
}

function Ask($application, $method, $path) {
    $answer = Invoke-WebRequest "$($application.Root)/api/$path" -Method $method -UseBasicParsing `
        -WebSession $application.Session -Headers @{ Origin = $application.Root } -TimeoutSec 120
    $answer.Content | ConvertFrom-Json
}

Say "Until $($Deadline.ToString('s')), or $Silence minutes of silence."
while ((Get-Date) -lt $Deadline -and (Get-Item $Beat).LastWriteTime -gt (Get-Date).AddMinutes(-$Silence)) {
    Start-Sleep 30
}
Say 'Time to delete everything.'
while ($true) {
    try {
        $application = Open-Application
        $labs = @((Ask $application GET 'labs').labs)
        if (-not $labs) { break }
        foreach ($lab in $labs) {
            Say "Deleting $($lab.id)"
            try { $null = Ask $application DELETE "labs/$($lab.id)" } catch { Say "$_" }
        }
    } catch { Say "$_" }
    Start-Sleep 30
}
Say 'There are no labs left.'
