# Makes the installer, only with what Windows has: its own Windows Installer writes the package, and
# makecab compresses the files. Each table is explained in
# https://learn.microsoft.com/windows/win32/msi/database-tables
#
# It has no pages: there is nothing to choose. When it ends, the program opens. It is for the whole
# computer because part of the program can run as administrator, so nobody else should be able to
# change it.
param(
    # Folder with the program and the licenses.
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][string]$Target
)
$ErrorActionPreference = 'Stop'

$files = @(Get-ChildItem $Package -File | Sort-Object Name)
$program = $files | Where-Object Name -EQ 'platform.exe'
# The program says the brand.
$name = $program.VersionInfo.ProductName
$identifier = $program.VersionInfo.InternalName
$version = $program.VersionInfo.ProductVersion
$Target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Target)
$work = New-Item (Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())) -ItemType Directory

# Windows knows by these ones that two versions are of the same program, so each brand has its own.
function Get-Code($of) {
    $hash = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes("$identifier $of"))
    [guid]::new([byte[]]$hash[0..15]).ToString('B').ToUpper()
}
function New-Code { [guid]::NewGuid().ToString('B').ToUpper() }

# Windows Installer does not tell PowerShell what its objects have.
function Invoke-Method($object, $method, $arguments = @(), $kind = 'InvokeMethod') {
    [__ComObject].InvokeMember($method, $kind, $null, $object, [object[]]$arguments)
}

# The files are inside the package, compressed together. There each one has a name without symbols.
$number = 0
$rows = foreach ($file in $files) {
    $number++
    $key = if ($file -eq $program) { 'program' } else { "file$number" }
    $short = 'FILE{0}{1}' -f $number, $file.Extension.ToUpper()
    $itsVersion = if ($file -eq $program) { "$version.0" }
    , @($key, 'application', "$short|$($file.Name)", [int]$file.Length, $itsVersion, $null, 512, $number)
}
$order = @(
    '.Set MaxDiskSize=0', '.Set Cabinet=on', '.Set Compress=on'
    '.Set CompressionType=LZX', '.Set CompressionMemory=21'
    '.Set CabinetNameTemplate=files.cab', ".Set DiskDirectoryTemplate=`"$work`""
    ".Set RptFileName=`"$work\report`"", ".Set InfFileName=`"$work\inf`""
    for ($i = 0; $i -lt $files.Count; $i++) { "`"$($files[$i].FullName)`" $($rows[$i][0])" }
)
Set-Content "$work\order" $order -Encoding ansi
makecab.exe /F "$work\order" | Out-Null
if ($LASTEXITCODE) { throw 'The files have not been compressed.' }
$icon = Resolve-Path (Join-Path $PSScriptRoot '..\..\brand\logo.ico')

# Kinds of actions: https://learn.microsoft.com/windows/win32/msi/custom-action-types
$set = 51
$stop = 19
$run = 50
$anyway = 64
$andForget = 128

# In the registry: https://learn.microsoft.com/windows/win32/msi/reglocator-table
$ofTheUser = 1
$itsValue = 2

$tables = [ordered]@{
    Property = 'Property CHAR(72) NOT NULL, Value LONGCHAR NOT NULL LOCALIZABLE', @(
        , @('ProductName', $name)
        , @('ProductVersion', $version)
        , @('ProductCode', (New-Code))
        , @('UpgradeCode', (Get-Code 'program'))
        , @('ProductLanguage', '1033')
        , @('Manufacturer', $name)
        , @('ALLUSERS', '1')
        , @('ARPNOMODIFY', '1')
        , @('ARPPRODUCTICON', 'logo.ico')
        , @('DISABLEADVTSHORTCUTS', '1')
        # It has no windows of its own. Without this, with a double click Windows takes the search of the previous
        # version and that of the refusal for done, and does neither:
        # https://learn.microsoft.com/windows/win32/msi/limitui
        , @('LIMITUI', '1')
        , @('SecureCustomProperties', 'PREVIOUS;REBOOTPROMPT')
        # The version that is installed takes the place of the one that there was, whichever it was.
        , @('REINSTALLMODE', 'amus')
        # The program closes itself, and saves the labs before. The previous one can still be turning off
        # labs of other computers: Windows sets its file aside, and deletes it when the computer restarts.
        , @('MSIRESTARTMANAGERCONTROL', 'Disable')
        , @('REBOOT', 'ReallySuppress')
    )
    Directory = 'Directory CHAR(72) NOT NULL, Directory_Parent CHAR(72), DefaultDir CHAR(255) NOT NULL LOCALIZABLE', @(
        , @('TARGETDIR', $null, 'SourceDir')
        , @('ProgramFiles64Folder', 'TARGETDIR', '.')
        , @('folder', 'ProgramFiles64Folder', "PROGRAM|$name")
        , @('ProgramMenuFolder', 'TARGETDIR', '.')
    )
    Component = 'Component CHAR(72) NOT NULL, ComponentId CHAR(38), Directory_ CHAR(72) NOT NULL, Attributes SHORT NOT NULL, Condition CHAR(255), KeyPath CHAR(72)', @(
        , @('application', (Get-Code 'application'), 'folder', 256, $null, 'program')
    )
    Feature = 'Feature CHAR(38) NOT NULL, Feature_Parent CHAR(38), Title CHAR(64) LOCALIZABLE, Description CHAR(255) LOCALIZABLE, Display SHORT, Level SHORT NOT NULL, Directory_ CHAR(72), Attributes SHORT NOT NULL', @(
        , @('all', $null, $name, $null, 1, 1, $null, 0)
    )
    FeatureComponents = 'Feature_ CHAR(38) NOT NULL, Component_ CHAR(72) NOT NULL', @(
        , @('all', 'application')
    )
    File = 'File CHAR(72) NOT NULL, Component_ CHAR(72) NOT NULL, FileName CHAR(255) NOT NULL LOCALIZABLE, FileSize LONG NOT NULL, Version CHAR(72), Language CHAR(20), Attributes SHORT, Sequence SHORT NOT NULL', $rows
    Media = 'DiskId SHORT NOT NULL, LastSequence SHORT NOT NULL, DiskPrompt CHAR(64) LOCALIZABLE, Cabinet CHAR(255), VolumeLabel CHAR(32), Source CHAR(72)', @(
        , @(1, $files.Count, $null, '#files.cab', $null, $null)
    )
    Icon = 'Name CHAR(72) NOT NULL, Data OBJECT NOT NULL', @(
        , @('logo.ico', $icon)
    )
    Shortcut = 'Shortcut CHAR(72) NOT NULL, Directory_ CHAR(72) NOT NULL, Name CHAR(128) NOT NULL LOCALIZABLE, Component_ CHAR(72) NOT NULL, Target CHAR(72) NOT NULL, Arguments CHAR(255), Description CHAR(255) LOCALIZABLE, Hotkey SHORT, Icon_ CHAR(72), IconIndex SHORT, ShowCmd SHORT, WkDir CHAR(72)', @(
        , @('menu', 'ProgramMenuFolder', "PROGRAM|$name", 'application', 'all', $null, $null, $null, $null, $null, $null, $null)
    )
    Upgrade = 'UpgradeCode CHAR(38) NOT NULL, VersionMin CHAR(20), VersionMax CHAR(20), Language CHAR(255), Attributes LONG NOT NULL, Remove CHAR(255), ActionProperty CHAR(72) NOT NULL', @(
        , @((Get-Code 'program'), '0.0.0', $null, $null, 256, $null, 'PREVIOUS')
    )
    # The program that is installed is asked before changing it, as the person who installs it and not as
    # administrator. Windows can be unable to start it, as when it is damaged or something blocks it, and
    # installing it again is what fixes that. So how it ends does not matter: it only stops if the program
    # has written why.
    CustomAction = 'Action CHAR(72) NOT NULL, Type SHORT NOT NULL, Source CHAR(72), Target CHAR(255)', @(
        , @('SayProgram', $set, 'PROGRAM', "[ProgramFiles64Folder]$name\$($program.Name)")
        , @('SayMoment', $set, 'MOMENT', '[Date] [Time]')
        , @('AskBeforeUninstalling', ($run + $anyway), 'PROGRAM', '--before-uninstalling "[MOMENT]" [UILevel]')
        , @('AskBeforeChanging', ($run + $anyway), 'PROGRAM', '--before-changing "[MOMENT]"')
        , @('StopIfRefused', $stop, $null, '[REFUSAL]')
        , @('PutFilesBack', $set, 'REINSTALL', 'ALL')
        , @('OpenProgram', ($run + $anyway + $andForget), 'PROGRAM', $null)
    )
    # Where it writes it. What it wrote at another moment does not count.
    AppSearch = 'Property CHAR(72) NOT NULL, Signature_ CHAR(72) NOT NULL', @(
        , @('REFUSAL', 'refusal')
    )
    RegLocator = 'Signature_ CHAR(72) NOT NULL, Root SHORT NOT NULL, Key CHAR(255) NOT NULL, Name CHAR(255), Type SHORT', @(
        , @('refusal', $ofTheUser, "Software\$identifier", '[MOMENT]', $itsValue)
    )
    # The search looks at it, although there is no file to find.
    Signature = 'Signature CHAR(72) NOT NULL, FileName CHAR(255) NOT NULL, MinVersion CHAR(20), MaxVersion CHAR(20), MinSize LONG, MaxSize LONG, MinDate LONG, MaxDate LONG, Languages CHAR(255)', @()
    InstallExecuteSequence = 'Action CHAR(72) NOT NULL, Condition CHAR(255), Sequence SHORT', @(
        , @('FindRelatedProducts', $null, 25)
        , @('SayProgram', $null, 30)
        , @('SayMoment', $null, 31)
        , @('AskBeforeUninstalling', 'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE', 40)
        , @('AskBeforeChanging', '(Installed OR PREVIOUS) AND NOT REMOVE="ALL"', 41)
        , @('AppSearch', $null, 50)
        , @('StopIfRefused', 'REFUSAL', 51)
        # Opening the installer of the version that there is: Windows alone would do nothing.
        , @('PutFilesBack', 'Installed AND NOT REMOVE AND NOT REINSTALL', 60)
        , @('ValidateProductID', $null, 700)
        , @('CostInitialize', $null, 800)
        , @('FileCost', $null, 900)
        , @('CostFinalize', $null, 1000)
        , @('InstallValidate', $null, 1400)
        , @('InstallInitialize', $null, 1500)
        , @('RemoveExistingProducts', $null, 1501)
        , @('ProcessComponents', $null, 1600)
        , @('UnpublishFeatures', $null, 1800)
        , @('RemoveShortcuts', $null, 3200)
        , @('RemoveFiles', $null, 3500)
        , @('InstallFiles', $null, 4000)
        , @('CreateShortcuts', $null, 4500)
        , @('RegisterUser', $null, 6000)
        , @('RegisterProduct', $null, 6100)
        , @('PublishFeatures', $null, 6300)
        , @('PublishProduct', $null, 6400)
        , @('InstallFinalize', $null, 6600)
        # Only if someone is looking, which is not so with /passive:
        # https://learn.microsoft.com/windows/win32/msi/standard-installer-command-line-options
        , @('OpenProgram', 'NOT REMOVE="ALL" AND UILevel>2 AND NOT REBOOTPROMPT', 6700)
    )
}
$keys = @{ FeatureComponents = 2; Upgrade = 5; AppSearch = 2 }

$installer = New-Object -ComObject WindowsInstaller.Installer
$createNew = 3
$database = Invoke-Method $installer OpenDatabase @($Target, $createNew)

function Invoke-Query($text, $values) {
    $query = Invoke-Method $database OpenView @($text)
    if ($null -eq $values) {
        Invoke-Method $query Execute
    } else {
        $record = Invoke-Method $installer CreateRecord @($values.Count)
        for ($i = 1; $i -le $values.Count; $i++) {
            $value = $values[$i - 1]
            if ($value -is [Management.Automation.PathInfo]) {
                Invoke-Method $record SetStream @($i, $value.Path)
            } elseif ($value -is [int]) {
                Invoke-Method $record IntegerData @($i, $value) SetProperty
            } elseif ($null -ne $value) {
                Invoke-Method $record StringData @($i, [string]$value) SetProperty
            }
        }
        Invoke-Method $query Execute @($record)
    }
    Invoke-Method $query Close
}

foreach ($table in $tables.Keys) {
    $columns, $content = $tables[$table]
    $names = $columns -split ', ' | ForEach-Object { '`' + ($_ -split ' ')[0] + '`' }
    $typed = $columns -split ', ' | ForEach-Object { $first, $rest = $_ -split ' ', 2; "``$first`` $rest" }
    $primary = $names[0..(($keys[$table] ?? 1) - 1)] -join ', '
    Invoke-Query "CREATE TABLE ``$table`` ($($typed -join ', ') PRIMARY KEY $primary)"
    $marks = (@('?') * $names.Count) -join ', '
    foreach ($row in $content) {
        Invoke-Query "INSERT INTO ``$table`` ($($names -join ', ')) VALUES ($marks)" $row
    }
}
Invoke-Query 'INSERT INTO `_Streams` (`Name`, `Data`) VALUES (?, ?)' @('files.cab', (Resolve-Path "$work\files.cab"))

# https://learn.microsoft.com/windows/win32/msi/summary-information-stream-property-set
$summary = Invoke-Method $database SummaryInformation @(20) GetProperty
$facts = @{
    1 = 1252; 2 = 'Installation Database'; 3 = $name; 4 = $name; 5 = 'Installer'; 7 = 'x64;1033'
    9 = New-Code; 14 = 500; 15 = 2; 18 = 'Windows Installer'; 19 = 2
}
foreach ($fact in $facts.GetEnumerator()) {
    Invoke-Method $summary Property @($fact.Key, $fact.Value) SetProperty
}
Invoke-Method $summary Persist
Invoke-Method $database Commit
# Until they are released, nobody else can open the file.
foreach ($object in $summary, $database, $installer) { $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($object) }
[GC]::Collect()
[GC]::WaitForPendingFinalizers()
Remove-Item $work -Recurse
