param(
    [string]$Artifacts,
    [string]$ApprovedExecutable
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$packageScript = Join-Path $repo 'scripts/package-windows.ps1'
$canonicalNotices = Join-Path $repo 'licenses/cloudflared-2026.12.0.txt'
$expectedNoticeHash = '41328a20af0ade950b857bd75a94dcdc7c8ca30ec35ea8c01f596e51b958d1d1'
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ('stackpad-windows-distribution-' + [guid]::NewGuid().ToString('N'))
$count = 0

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
    $script:count++
}

function Invoke-Packager([string]$Executable, [string]$Destination, [string]$OutputDirectory) {
    $args = @('-NoProfile', '-NonInteractive', '-File', $script:packageScript, '-Executable', $Executable, '-Destination', $Destination)
    if ($OutputDirectory) { $args += @('-Artifacts', $OutputDirectory) }
    $output = @(& pwsh @args 2>&1)
    return [pscustomobject]@{ ExitCode = $LASTEXITCODE; Output = ($output -join "`n") }
}

try {
    [void][IO.Directory]::CreateDirectory($tempRoot)
    $badExecutable = Join-Path $tempRoot 'synthetic-cloudflared.exe'
    $destination = Join-Path $tempRoot 'rejected-output'
    [IO.File]::WriteAllBytes($badExecutable, [byte[]](1, 2, 3, 4))

    $bad = Invoke-Packager $badExecutable $destination $null
    Assert-True ($bad.ExitCode -ne 0) 'Wrong executable digest must be rejected.'
    Assert-True ($bad.Output -match '(?i)hash|digest|checksum') 'Wrong digest failure must identify the checksum reason.'
    Assert-True (-not (Test-Path -LiteralPath $destination)) 'Wrong digest must not create a destination.'

    $existingDestination = Join-Path $tempRoot 'existing-output'
    [void][IO.Directory]::CreateDirectory($existingDestination)
    $sentinel = Join-Path $existingDestination 'keep.txt'
    [IO.File]::WriteAllText($sentinel, 'preserve me')
    $existing = Invoke-Packager $badExecutable $existingDestination $null
    Assert-True ($existing.ExitCode -ne 0) 'Existing destination must be rejected.'
    Assert-True (([IO.File]::ReadAllText($sentinel)) -ceq 'preserve me') 'Existing destination contents must remain unchanged.'

    $missing = Invoke-Packager (Join-Path $tempRoot 'missing.exe') (Join-Path $tempRoot 'missing-output') $null
    Assert-True ($missing.ExitCode -ne 0) 'Missing executable must be rejected.'
    Assert-True ($missing.Output -match '(?i)missing|not found|does not exist|executable|input') 'Missing executable error must be useful.'

    if ($Artifacts) {
        $setupFiles = @(Get-ChildItem -LiteralPath $Artifacts -Filter '*-setup.exe' -File)
        $portableFiles = @(Get-ChildItem -LiteralPath $Artifacts -Filter '*-portable.zip' -File)
        Assert-True ($setupFiles.Count -eq 1) 'Artifacts must contain exactly one NSIS setup executable.'
        Assert-True ($portableFiles.Count -eq 1) 'Artifacts must contain exactly one portable ZIP.'
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $archive = [IO.Compression.ZipFile]::OpenRead($portableFiles[0].FullName)
        try {
            $entries = @($archive.Entries | ForEach-Object { $_.FullName.Replace('\', '/') } | Sort-Object)
            $expectedEntries = @('stackpad-app.exe', 'tunnel/THIRD-PARTY-NOTICES.txt', 'tunnel/cloudflared.exe') | Sort-Object
            Assert-True ($entries.Count -eq 3 -and (($entries -join ',') -ceq ($expectedEntries -join ','))) 'Portable ZIP must contain only root app and the two tunnel files, without a wrapper folder.'

            $extracted = Join-Path $tempRoot 'portable-extracted'
            [void][IO.Directory]::CreateDirectory($extracted)
            [IO.Compression.ZipFile]::ExtractToDirectory($portableFiles[0].FullName, $extracted)
            $vendor = Join-Path $extracted 'tunnel/cloudflared.exe'
            $notices = Join-Path $extracted 'tunnel/THIRD-PARTY-NOTICES.txt'
            $vendorHash = (Get-FileHash -LiteralPath $vendor -Algorithm SHA256).Hash.ToLowerInvariant()
            Assert-True ($ApprovedExecutable -and (Test-Path -LiteralPath $ApprovedExecutable -PathType Leaf)) 'Artifact verification requires the official pinned executable input.'
            $approvedHash = (Get-FileHash -LiteralPath $ApprovedExecutable -Algorithm SHA256).Hash.ToLowerInvariant()
            Assert-True ($vendorHash -ceq $approvedHash) 'Extracted vendor executable must retain the official pinned input SHA-256.'
            $noticeHash = (Get-FileHash -LiteralPath $notices -Algorithm SHA256).Hash.ToLowerInvariant()
            $canonicalHash = (Get-FileHash -LiteralPath $canonicalNotices -Algorithm SHA256).Hash.ToLowerInvariant()
            Assert-True ($noticeHash -ceq $expectedNoticeHash) 'Extracted notices must match the fixed canonical SHA-256.'
            Assert-True ($noticeHash -ceq $canonicalHash) 'Extracted notices must match canonical repository notices.'
        }
        finally { $archive.Dispose() }
    }

    Write-Output "PASS: $count distribution assertions"
    exit 0
}
catch {
    Write-Error $_
    exit 1
}
finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}
