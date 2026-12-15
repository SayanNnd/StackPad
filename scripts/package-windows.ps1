param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$Destination
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$app = Join-Path $repo 'app'
$notices = Join-Path $repo 'licenses/cloudflared-2026.12.0.txt'
$expectedNoticesHash = '41328a20af0ade950b857bd75a94dcdc7c8ca30ec35ea8c01f596e51b958d1d1'
$workTemporary = $null
$publishTemporary = $null
$previousTargetDir = $env:CARGO_TARGET_DIR

try {
    $destinationPath = [IO.Path]::GetFullPath($Destination)
    if (Test-Path -LiteralPath $destinationPath) { throw 'Package destination already exists.' }
    if (-not (Test-Path -LiteralPath $Executable -PathType Leaf)) { throw 'Executable is missing or is not a file.' }
    if (-not (Test-Path -LiteralPath $notices -PathType Leaf)) { throw 'Canonical cloudflared notices file is missing.' }
    if ((Get-FileHash -LiteralPath $notices -Algorithm SHA256).Hash -ine $expectedNoticesHash) { throw 'Canonical notices checksum does not match the pinned SHA-256 digest.' }

    $destinationParent = [IO.Path]::GetDirectoryName($destinationPath)
    if (-not (Test-Path -LiteralPath $destinationParent -PathType Container)) { throw 'Package destination parent directory does not exist.' }
    if (-not (Test-Path -LiteralPath (Join-Path $app 'node_modules/.bin/tauri.cmd') -PathType Leaf)) { throw 'App dependencies are missing; run npm ci in app first.' }

    $workTemporary = Join-Path ([IO.Path]::GetTempPath()) ('sp' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($workTemporary)
    $publishTemporary = Join-Path $destinationParent ('.sp-' + [guid]::NewGuid().ToString('N') + '.tmp')
    [void][IO.Directory]::CreateDirectory($publishTemporary)
    $stage = Join-Path $workTemporary 'stage'
    & pwsh -NoProfile -NonInteractive -File (Join-Path $PSScriptRoot 'stage-cloudflared.ps1') -Executable $Executable -Notices $notices -Destination $stage
    if ($LASTEXITCODE -ne 0) { throw 'Pinned cloudflared staging failed.' }

    $stageTunnel = Join-Path $stage 'tunnel'
    $overlayPath = Join-Path $workTemporary 'tauri.release.conf.json'
    $overlay = @{
        build = @{ frontendDist = 'ui/dist' }
        bundle = @{
            active = $true
            targets = @('nsis')
            resources = @{
                (Join-Path $stageTunnel 'cloudflared.exe') = 'tunnel/cloudflared.exe'
                (Join-Path $stageTunnel 'THIRD-PARTY-NOTICES.txt') = 'tunnel/THIRD-PARTY-NOTICES.txt'
            }
        }
    } | ConvertTo-Json -Depth 8
    [IO.File]::WriteAllText($overlayPath, $overlay, [Text.UTF8Encoding]::new($false))

    $buildRoot = Join-Path $workTemporary 'target'
    $env:CARGO_TARGET_DIR = $buildRoot
    $env:CARGO_NET_OFFLINE = 'true'
    Push-Location $app
    try {
        & npm.cmd run tauri:build -- --config $overlayPath --target x86_64-pc-windows-msvc --bundles nsis --ci -- --locked --offline
        if ($LASTEXITCODE -ne 0) { throw 'Tauri Windows release build failed.' }
    }
    finally { Pop-Location }

    $releaseExe = Join-Path $buildRoot 'x86_64-pc-windows-msvc/release/stackpad-app.exe'
    $nsisDirectory = Join-Path $buildRoot 'x86_64-pc-windows-msvc/release/bundle/nsis'
    $setups = @(Get-ChildItem -LiteralPath $nsisDirectory -Filter '*-setup.exe' -File)
    if (-not (Test-Path -LiteralPath $releaseExe -PathType Leaf) -or $setups.Count -ne 1) { throw 'Build did not produce exactly one NSIS installer and the release executable.' }

    $preparedArtifacts = $publishTemporary
    $version = (Get-Content -LiteralPath (Join-Path $app 'tauri.conf.json') -Raw | ConvertFrom-Json).version
    $portableName = "StackPad_${version}_x64-portable.zip"
    Copy-Item -LiteralPath $setups[0].FullName -Destination (Join-Path $preparedArtifacts $setups[0].Name)
    $portableRoot = Join-Path $workTemporary 'portable'
    [void][IO.Directory]::CreateDirectory($portableRoot)
    Copy-Item -LiteralPath $releaseExe -Destination (Join-Path $portableRoot 'stackpad-app.exe')
    Copy-Item -LiteralPath $stageTunnel -Destination $portableRoot -Recurse
    [IO.Compression.ZipFile]::CreateFromDirectory($portableRoot, (Join-Path $preparedArtifacts $portableName))
    [IO.Directory]::Move($preparedArtifacts, $destinationPath)
    Write-Output "Created Windows installer and portable archive in '$destinationPath'."
    exit 0
}
catch {
    [Console]::Error.WriteLine("Packaging failed: $($_.Exception.Message)")
    exit 1
}
finally {
    $env:CARGO_TARGET_DIR = $previousTargetDir
    if ($workTemporary -and (Test-Path -LiteralPath $workTemporary)) { Remove-Item -LiteralPath $workTemporary -Recurse -Force -ErrorAction SilentlyContinue }
    if ($publishTemporary -and (Test-Path -LiteralPath $publishTemporary)) { Remove-Item -LiteralPath $publishTemporary -Recurse -Force -ErrorAction SilentlyContinue }
}
