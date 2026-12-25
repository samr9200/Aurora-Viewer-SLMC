# Run from the isolated worktree root after building aurora-viewer.
# All settings are launch-local; the demo never connects to a grid.
param(
    [ValidateSet('plaza-rt','plaza-raster','crowd-rt','crowd-raster','all')]
    [string]$Scenario = 'all',
    [int]$CaptureFrame = 1200,
    [ValidateSet('grid','avatars','direct','direct-check','list','list-check')]
    [string]$TargetMode = 'grid',
    [ValidateSet('ml','ml-zoom-alt')]
    [string]$CameraMode = 'ml-zoom-alt',
    [string]$Gpu = 'auto',
    [switch]$Hud,
    [ValidatePattern('^[a-zA-Z0-9-]+$')]
    [string]$OutputFolder = 'cover-lists'
)
$ErrorActionPreference = 'Stop'
$viewer = (Resolve-Path './target/debug/aurora-viewer.exe').Path
$destination = Join-Path './.scratch' $OutputFolder
New-Item -ItemType Directory -Force $destination | Out-Null
$output = (Resolve-Path $destination).Path
$scenarios = if ($Scenario -eq 'all') { @('plaza-rt','plaza-raster','crowd-rt','crowd-raster') } else { @($Scenario) }
$settings = @{
    AURORA_DEMO = '1'
    AURORA_PROFILE = '1'
    AURORA_COVER_BENCH = $TargetMode
    AURORA_COVER_HUD = if ($Hud) { '1' } else { '0' }
    AURORA_CAPTURE_EXIT = '1'
    AURORA_CAPTURE_FRAMES = [string]$CaptureFrame
    AURORA_GRAPHICS_PRESET = 'medium'
    AURORA_SHADOWS = '3'
    AURORA_RT_GI = '0'
    AURORA_RT_LIGHTS = '0'
    AURORA_RT_REFLECTIONS = '0'
    AURORA_WINDOW_SIZE = '960,540'
    AURORA_FPS_LIMIT = '60'
    AURORA_RENDER_SCALE = '100'
    AURORA_MAX_TEXTURE_RES = '512'
    AURORA_TEXTURE_BUDGET_MB = '1536'
    AURORA_DEMO_CAMERA = $CameraMode
    AURORA_GPU = $Gpu
    RUST_LOG = 'info'
}
$keys = @($settings.Keys) + @('AURORA_RT_SHADOWS','AURORA_DEMO_CROWD','AURORA_DEMO_TEXTURES','AURORA_CAPTURE','AURORA_LOG_NAME')
$saved = @{}
foreach ($key in $keys) { $saved[$key] = [Environment]::GetEnvironmentVariable($key, 'Process') }
try {
    foreach ($key in $settings.Keys) { [Environment]::SetEnvironmentVariable($key, $settings[$key], 'Process') }
    foreach ($name in $scenarios) {
        $runName = if ($CameraMode -eq 'ml-zoom-alt') { "$name-ml" } else { $name }
        if ($TargetMode -ne 'grid') { $runName = "$runName-$TargetMode" }
        if ($Hud) { $runName = "$runName-hud" }
        if ($Gpu -ne 'auto') { $runName = "$runName-gpu$($Gpu -replace '[^a-zA-Z0-9]', '-')" }
        $env:AURORA_RT_SHADOWS = if ($name.EndsWith('-rt')) { '1' } else { '0' }
        $env:AURORA_DEMO_CROWD = if ($name.StartsWith('crowd-')) { '32,busy' } else { '8' }
        $env:AURORA_DEMO_TEXTURES = if ($name.StartsWith('crowd-')) { '750' } else { '0' }
        $env:AURORA_CAPTURE = Join-Path $output "$runName.png"
        $env:AURORA_LOG_NAME = "aurora-$OutputFolder-$runName"
        Write-Host "Running $runName at frame $CaptureFrame..."
        & $viewer '--title' "Test cover-$runName [AUTOMATION - DO NOT TOUCH]" *>&1 | Tee-Object -FilePath (Join-Path $output "$runName-console.txt") | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "$name exited with code $LASTEXITCODE" }
        $log = Join-Path $env:LOCALAPPDATA "Aurora/AuroraViewer/data/logs/aurora-$OutputFolder-$runName.log"
        if (Test-Path -LiteralPath $log) {
            Select-String -LiteralPath $log -Pattern 'cover bench frame=|rt shadows: pose|perf settings|cover experiment:' |
                ForEach-Object { $_.Line } | Set-Content -LiteralPath (Join-Path $output "$runName-timing.txt")
        } else {
            Select-String -LiteralPath (Join-Path $output "$runName-console.txt") -Pattern 'cover bench frame=|rt shadows: pose|perf settings|cover experiment:' |
                ForEach-Object { $_.Line } | Set-Content -LiteralPath (Join-Path $output "$runName-timing.txt")
        }
        $measurements = @(Select-String -LiteralPath (Join-Path $output "$runName-timing.txt") -Pattern 'cover bench frame=')
        Write-Host "$runName reported $($measurements.Count) measurements."
        if ($measurements.Count -eq 0) { throw "$name did not produce cover timings" }
        if ($name.EndsWith('-rt') -and -not ($measurements.Line -match ' rt=true ')) {
            throw "$runName had no resident ray-tracing measurements; increase the capture frame and retry"
        }
    }
} finally {
    foreach ($key in $keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key], 'Process') }
}
