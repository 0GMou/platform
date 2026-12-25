# Makes the package for the Microsoft Store, which signs it when it is published. The identity is the one
# that Partner Center gives when the name is reserved: these are only for the tests.
param(
    # Folder with the program and the licenses.
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][string]$Target,
    [string]$Identity = 'Test.Platform',
    [string]$Publisher = 'CN=Test',
    [string]$PublisherName = 'Test'
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$brand = Join-Path $PSScriptRoot '..\..\brand'
$names = Get-Content (Join-Path $brand 'brand.json') -Raw | ConvertFrom-Json
$folder = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
Copy-Item $Package $folder -Recurse

$values = @{
    'name' = $names.name
    'identifier' = $names.identifier
    'version' = (Get-Item (Join-Path $Package 'platform.exe')).VersionInfo.ProductVersion
    'identity' = $Identity
    'publisher' = $Publisher
    'publisher-name' = $PublisherName
}
$manifest = Get-Content (Join-Path $PSScriptRoot 'store.xml') -Raw
foreach ($value in $values.GetEnumerator()) {
    $manifest = $manifest.Replace("@$($value.Key)@", [Security.SecurityElement]::Escape($value.Value))
}
Set-Content (Join-Path $folder 'AppxManifest.xml') $manifest -Encoding utf8

$icon = [Drawing.Icon]::new((Resolve-Path (Join-Path $brand 'logo.ico')).Path, 256, 256).ToBitmap()
foreach ($size in 44, 50, 150) {
    $logo = [Drawing.Bitmap]::new($size, $size)
    $canvas = [Drawing.Graphics]::FromImage($logo)
    $canvas.InterpolationMode = 'HighQualityBicubic'
    $canvas.PixelOffsetMode = 'HighQuality'
    $canvas.DrawImage($icon, 0, 0, $size, $size)
    $logo.Save((Join-Path $folder "logo-$size.png"))
}

$tools = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" | Sort-Object FullName
& $tools[-1].FullName pack /o /d $folder /p $Target
if ($LASTEXITCODE) { throw 'The package has not been made.' }
Remove-Item $folder -Recurse
