<#
.SYNOPSIS
    Builds and verifies an unsigned Windows installer ZIP from a locally
    compiled Aurora Combat viewer. The destination must be a new directory.
.EXAMPLE
    ./scripts/package-combat.ps1 -Exe target/release/aurora-combat.exe -Out ../Distribution
#>
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Out,
    [string]$MakeNsis = "${env:ProgramFiles(x86)}\NSIS\Bin\makensis.exe",
    [string]$CrtDirectory
)

$ErrorActionPreference = 'Stop'
$source = Split-Path $PSScriptRoot -Parent
$exePath = (Resolve-Path -LiteralPath $Exe).Path
$combatExeName = 'aurora-combat.exe'
$inputExeName = [IO.Path]::GetFileName($exePath)
if ($inputExeName -notin @('aurora-viewer.exe', $combatExeName)) {
    throw 'Build Aurora Combat first (scripts/build-combat.ps1).'
}
if (Test-Path -LiteralPath $Out) { throw 'Choose a new output directory.' }
if (-not (Test-Path -LiteralPath $MakeNsis)) { throw "NSIS compiler missing at $MakeNsis" }
if (-not $CrtDirectory) {
    $crtCandidates = foreach ($programFiles in @($env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        Get-ChildItem -Path "$programFiles\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" `
            -Directory -ErrorAction SilentlyContinue
    }
    $CrtDirectory = $crtCandidates | Sort-Object { [version]$_.Parent.Parent.Name } -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $CrtDirectory -or -not (Test-Path -LiteralPath (Join-Path $CrtDirectory 'vcruntime140.dll'))) {
    throw 'Provide the Visual C++ x64 redistributable CRT directory with -CrtDirectory.'
}
$version = (& $exePath --version --language=en | Out-String).Trim() -replace '^Aurora Viewer ', ''
if ($LASTEXITCODE -ne 0 -or $version -notmatch '^\d+\.\d+\.\d+([+-][0-9A-Za-z.+-]+)?$') {
    throw 'Invalid viewer version.'
}
$branch = (git -C $source branch --show-current).Trim()
$revision = (git -C $source rev-parse HEAD).Trim()
$outPath = (New-Item -ItemType Directory -Path $Out).FullName
$payload = Join-Path $outPath 'payload'
$bundle = (New-Item -ItemType Directory -Path (Join-Path $outPath 'bundle')).FullName
$name = "Aurora-Combat-$version-windows-x64"

& "$PSScriptRoot/package.ps1" -Exe $exePath -Out $payload -Source $source
if ($inputExeName -ne $combatExeName) {
    Move-Item -LiteralPath (Join-Path $payload $inputExeName) -Destination (Join-Path $payload $combatExeName)
}
Get-ChildItem -LiteralPath $CrtDirectory -File -Filter '*.dll' | Copy-Item -Destination $payload
Copy-Item -LiteralPath (Join-Path $source 'THIRD-PARTY-LICENSES.md') -Destination $payload
Copy-Item -LiteralPath (Join-Path $source 'docs/COMBAT.md') -Destination $payload
@"
Aurora Combat for Windows x64

Compiled viewer version $version
Branch $branch
Base revision $revision

Extract the complete ZIP and run Aurora-Combat-Setup.exe. The setup installs
under your user account, creates Start menu shortcuts, and registers an
uninstaller. Exit every running Aurora Combat or Aurora Viewer instance before
installing an update. Setup reuses the previous Combat installation directory
and launches aurora-combat.exe. Existing Aurora Viewer data and preferences are
shared and kept in the same user profile across updates.
You can choose the application folder during setup. The Microsoft Visual C++
x64 runtime libraries are included beside the viewer executable.

This is an unsigned development build of Aurora Combat. Windows may display
a publisher warning. The upstream updater does not offer releases to this
development version. Obtain future Combat builds from its distributor.

Enable the Aurora bridge and your preferred features in Preferences under
World and rendering > Combat. See COMBAT.md for faction coloring and other
combat feature details. Keep the accompanying source archive available when
redistributing the viewer under the included GPL license.
"@ | Set-Content -LiteralPath (Join-Path $payload 'INSTALL.txt') -Encoding UTF8

# The uninstaller removes only files from this package and empty directories.
$files = @(Get-ChildItem -LiteralPath $payload -File -Recurse)
$uninstall = Join-Path $outPath 'uninstall-files.nsh'
$uninstallLines = @($files | ForEach-Object {
    $relative = $_.FullName.Substring($payload.Length + 1)
    'Delete "$INSTDIR\{0}"' -f $relative
})
$uninstallLines += @(Get-ChildItem -LiteralPath $payload -Directory -Recurse |
    Sort-Object { $_.FullName.Length } -Descending | ForEach-Object {
        $relative = $_.FullName.Substring($payload.Length + 1)
        'RMDir "$INSTDIR\{0}"' -f $relative
    })
$uninstallLines | Set-Content -LiteralPath $uninstall -Encoding UTF8

$setup = Join-Path $bundle 'Aurora-Combat-Setup.exe'
$nsisArguments = @('/V3', ('"/DSETUP={0}"' -f $setup), ('"/DPAYLOAD={0}"' -f $payload),
    ('"/DUNINSTALL_FILES={0}"' -f $uninstall), ('"/DVERSION={0}"' -f $version),
    ('"/DICON={0}"' -f (Join-Path $source 'assets/branding/aurora.ico')),
    ('"{0}"' -f (Join-Path $source 'packaging/windows/aurora-combat.nsi')))
$nsisLog = Join-Path $outPath 'nsis.log'
$compiler = Start-Process -FilePath $MakeNsis -ArgumentList $nsisArguments -Wait -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput $nsisLog -RedirectStandardError (Join-Path $outPath 'nsis-errors.log')
Get-Content -LiteralPath $nsisLog
if ($compiler.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $setup)) { throw 'NSIS setup compilation failed.' }

# Install into a fresh disposable folder without changing the test account.
$verified = Join-Path $outPath 'verified-install'
$process = Start-Process -FilePath $setup -ArgumentList "/S /VERIFY /D=$verified" -Wait -PassThru -WindowStyle Hidden
if ($process.ExitCode -ne 0) { throw "Installer returned $($process.ExitCode)." }

# Exercise an in-place update with an old executable and disposable user
# data. The actual user's profile and registry are never used for this check.
$verifyProfile = Join-Path $outPath 'verified-profile'
New-Item -ItemType Directory -Path $verifyProfile | Out-Null
$verifySettings = Join-Path $verifyProfile 'settings.json'
$unmanaged = Join-Path $verified 'local-preferences.json'
$sampleSettings = '{"combat":{"active_targeting":true},"theme":"test"}'
[IO.File]::WriteAllText($verifySettings, $sampleSettings)
[IO.File]::WriteAllText($unmanaged, $sampleSettings)
[IO.File]::WriteAllText((Join-Path $verified $combatExeName), 'previous combat build')
$process = Start-Process -FilePath $setup -ArgumentList "/S /VERIFY /D=$verified" -Wait -PassThru -WindowStyle Hidden
if ($process.ExitCode -ne 0) { throw "Installer upgrade returned $($process.ExitCode)." }
if ([IO.File]::ReadAllText($verifySettings) -ne $sampleSettings -or [IO.File]::ReadAllText($unmanaged) -ne $sampleSettings) {
    throw 'Installer upgrade modified existing user data.'
}
foreach ($file in $files) {
    $relative = $file.FullName.Substring($payload.Length + 1)
    $installed = Join-Path $verified $relative
    if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $installed).Hash) {
        throw "Installed file differs from package: $relative"
    }
}
$installedVersion = (& (Join-Path $verified $combatExeName) --version --language=en | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or $installedVersion -ne "Aurora Viewer $version") { throw 'Installed viewer version mismatch.' }
Write-Host "Verified $($files.Count) installed files, $installedVersion, and preserved upgrade settings"

# Keep the licences and installation instructions directly readable in the ZIP.
Get-ChildItem -LiteralPath $payload | Where-Object Name -ne $combatExeName |
    Copy-Item -Destination $bundle -Recurse
$zip = Join-Path $outPath "$name.zip"
Compress-Archive -Path (Join-Path $bundle '*') -DestinationPath $zip -CompressionLevel Optimal
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    if (-not $archive.GetEntry('Aurora-Combat-Setup.exe')) { throw 'Setup missing from ZIP.' }
    foreach ($entry in $archive.Entries) {
        if ($entry.Name) { $stream = $entry.Open(); try { $stream.CopyTo([IO.Stream]::Null) } finally { $stream.Dispose() } }
    }
} finally { $archive.Dispose() }
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $name.zip" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
Write-Host "Ready: $zip"
