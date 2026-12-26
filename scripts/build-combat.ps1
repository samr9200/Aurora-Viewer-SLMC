<#
.SYNOPSIS
    Build the local Combat worktree and publish its stable test launcher,
    target/debug/aurora-combat.exe (or target/release with -Release).
.EXAMPLE
    ./scripts/build-combat.ps1 -Offline
.EXAMPLE
    ./scripts/build-combat.ps1 -StageOnly
#>
param(
    [switch]$Release,
    [switch]$Offline,
    [switch]$StageOnly
)

$ErrorActionPreference = 'Stop'
$source = Split-Path $PSScriptRoot -Parent
$target = Join-Path $source 'target'
$profile = if ($Release) { 'release' } else { 'debug' }
$folder = Join-Path $target $profile
$compiled = Join-Path $folder 'aurora-viewer.exe'
$launcher = Join-Path $folder 'aurora-combat.exe'

if (-not $StageOnly) {
    if (-not $env:AWS_LC_SYS_CMAKE) { $env:AWS_LC_SYS_CMAKE = '1' }
    if (-not $env:AWS_LC_SYS_PREBUILT_NASM) { $env:AWS_LC_SYS_PREBUILT_NASM = '1' }
    $cargoArgs = @('build', '-p', 'aurora-viewer', '--locked', '--target-dir', $target)
    if ($Release) { $cargoArgs += '--release' }
    if ($Offline) { $cargoArgs += '--offline' }
    Push-Location -LiteralPath $source
    try {
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "Viewer build failed with exit code $LASTEXITCODE." }
    } finally {
        Pop-Location
    }
}
if (-not (Test-Path -LiteralPath $compiled -PathType Leaf)) {
    throw "Compiled viewer missing at $compiled"
}

# Stage the complete image before replacing our stable launcher. If it is
# running, Windows keeps the previous executable in place; do not create
# additional differently named test executables.
$staged = Join-Path $folder ('.aurora-combat-' + [Guid]::NewGuid().ToString('N') + '.tmp')
$backup = "$staged.backup"
try {
    Copy-Item -LiteralPath $compiled -Destination $staged
    if ((Get-FileHash -LiteralPath $compiled).Hash -ne (Get-FileHash -LiteralPath $staged).Hash) {
        throw 'Combat executable verification failed.'
    }
    if (Test-Path -LiteralPath $launcher) {
        try {
            # PowerShell may marshal a null backup argument as an empty
            # path, which File.Replace rejects. Use a real temporary backup.
            [IO.File]::Replace($staged, $launcher, $backup)
        } catch {
            throw "Could not replace $launcher. Close the running Aurora Combat viewer and retry staging. $($_.Exception.Message)"
        }
        Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
    } else {
        [IO.File]::Move($staged, $launcher)
    }
} finally {
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
}
Write-Host "Ready: $launcher"
