param(
    [string]$ApprovedExecutable
)

$ErrorActionPreference = 'Stop'
$stageScript = Join-Path (Split-Path $PSScriptRoot -Parent) 'scripts/stage-cloudflared.ps1'
$expectedHash = 'd0e5ea55d46d0d28e5b55029f5a960b08751594634eb75e43652aeeb0082bcba'
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ('stackpad-tunnel-staging-' + [guid]::NewGuid().ToString('N'))
$count = 0

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
    $script:count++
}

function Invoke-Stager([string]$Executable, [string]$Notices, [string]$Destination) {
    $output = @(& pwsh -NoProfile -NonInteractive -File $script:stageScript -Executable $Executable -Notices $Notices -Destination $Destination 2>&1)
    return [pscustomobject]@{ ExitCode = $LASTEXITCODE; Output = ($output -join "`n") }
}

try {
    New-Item -ItemType Directory -Path $tempRoot | Out-Null
    $exe = Join-Path $tempRoot 'fake-cloudflared.exe'
    $notices = Join-Path $tempRoot 'notices.txt'
    $emptyNotices = Join-Path $tempRoot 'empty-notices.txt'
    $missing = Join-Path $tempRoot 'missing.exe'
    $badDestination = Join-Path $tempRoot 'bad-stage'
    $goodDestination = Join-Path $tempRoot 'existing-stage'
    [IO.File]::WriteAllBytes($exe, [byte[]](1, 2, 3, 4))
    [IO.File]::WriteAllText($notices, 'Synthetic notice for staging tests.')
    [IO.File]::WriteAllText($emptyNotices, '')

    $bad = Invoke-Stager $exe $notices $badDestination
    Assert-True ($bad.ExitCode -ne 0) 'Bad digest must be rejected.'
    Assert-True (-not (Test-Path $badDestination)) 'Rejected digest must not create a partial destination.'
    Assert-True ($bad.Output -match '(?i)hash|digest|checksum') 'Bad digest failure must give a useful, sanitized reason.'

    $absent = Invoke-Stager $missing $notices (Join-Path $tempRoot 'missing-stage')
    Assert-True ($absent.ExitCode -ne 0) 'Missing executable must be rejected.'
    Assert-True ($absent.Output -match '(?i)missing|not found|does not exist|executable') 'Missing input failure must explain the reason.'

    $blank = Invoke-Stager $exe $emptyNotices (Join-Path $tempRoot 'empty-stage')
    Assert-True ($blank.ExitCode -ne 0) 'Empty notices must be rejected.'
    Assert-True ($blank.Output -match '(?i)notice|empty|blank') 'Empty notices failure must explain the reason.'
    Assert-True (-not (Test-Path (Join-Path $tempRoot 'empty-stage'))) 'Rejected notices must not create a partial destination.'

    New-Item -ItemType Directory -Path $goodDestination | Out-Null
    $sentinel = Join-Path $goodDestination 'keep.txt'
    [IO.File]::WriteAllText($sentinel, 'preserve me')
    $existing = Invoke-Stager $exe $notices $goodDestination
    Assert-True ($existing.ExitCode -ne 0) 'Existing destination must be rejected.'
    Assert-True ((Get-Content -Raw $sentinel) -ceq 'preserve me') 'Existing destination data must remain untouched.'

    if ($ApprovedExecutable) {
        $actualHash = (Get-FileHash -LiteralPath $ApprovedExecutable -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-True ($actualHash -ceq $expectedHash) 'Explicit approved executable must match the official pin.'
        $positiveDestination = Join-Path $tempRoot 'approved-stage'
        $positive = Invoke-Stager $ApprovedExecutable $notices $positiveDestination
        Assert-True ($positive.ExitCode -eq 0) 'Pinned executable should stage successfully.'
        $files = @(Get-ChildItem -LiteralPath $positiveDestination -Recurse -File | ForEach-Object { $_.FullName.Substring($positiveDestination.Length + 1).Replace('\', '/') } | Sort-Object)
        $expectedFiles = @('tunnel/cloudflared.exe', 'tunnel/THIRD-PARTY-NOTICES.txt') | Sort-Object
        Assert-True ($files.Count -eq 2 -and (($files -join ',') -ceq ($expectedFiles -join ','))) 'Stage must contain only the executable and notices at the specified paths.'
        $stagedExecutable = Join-Path $positiveDestination 'tunnel/cloudflared.exe'
        $stagedHash = (Get-FileHash -LiteralPath $stagedExecutable -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-True ($stagedHash -ceq $expectedHash) 'Staged executable must retain the official SHA-256 hash.'
        $stagedNotices = Join-Path $positiveDestination 'tunnel/THIRD-PARTY-NOTICES.txt'
        $sourceNoticeBytes = [IO.File]::ReadAllBytes($notices)
        $stagedNoticeBytes = [IO.File]::ReadAllBytes($stagedNotices)
        Assert-True ([Convert]::ToBase64String($stagedNoticeBytes) -ceq [Convert]::ToBase64String($sourceNoticeBytes)) 'Staged notices must preserve the exact source bytes.'
    }

    Write-Output "PASS: $count staging assertions"
    exit 0
}
catch {
    Write-Error $_
    exit 1
}
finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}
