$root = $PSScriptRoot
while ($root -and -not (Test-Path -LiteralPath (Join-Path $root 'docs/migration/MIGRATION_PLAN.md') -PathType Leaf)) {
    $parent = Split-Path -Parent $root
    if ($parent -eq $root) { $root = $null; break }
    $root = $parent
}
if (-not $root) {
    [Console]::Error.WriteLine('Could not locate repository root.')
    exit 1
}

$failures = @(
    $agentsPath = Join-Path $root 'AGENTS.md'
    if (-not (Test-Path -LiteralPath $agentsPath -PathType Leaf)) {
        'Missing root file: AGENTS.md'
    }
    else {
        $agents = Get-Content -Raw -LiteralPath $agentsPath
        $startMarker = '<!-- MIGRATION:START -->'
        $endMarker = '<!-- MIGRATION:END -->'
        $startMatches = [regex]::Matches($agents, [regex]::Escape($startMarker))
        $endMatches = [regex]::Matches($agents, [regex]::Escape($endMarker))
        if ($startMatches.Count -ne 1) {
            'AGENTS.md must contain exactly one <!-- MIGRATION:START --> marker.'
        }
        if ($endMatches.Count -ne 1) {
            'AGENTS.md must contain exactly one <!-- MIGRATION:END --> marker.'
        }
        if ($startMatches.Count -eq 1 -and $endMatches.Count -eq 1) {
            if ($startMatches[0].Index -ge $endMatches[0].Index) {
                'AGENTS.md migration markers are out of order.'
            }
            else {
                $migrationBlock = $agents.Substring(
                    $startMatches[0].Index + $startMatches[0].Length,
                    $endMatches[0].Index - $startMatches[0].Index - $startMatches[0].Length
                )
                if ($migrationBlock -notmatch '(?is)migration.{0,80}stops? at R12A|R12A.{0,80}migration.{0,30}stop') {
                    'AGENTS.md migration block must state migration stops at R12A.'
                }
                if ($migrationBlock -notmatch '(?is)Phase 13.{0,100}(normal Rust work|normal work in Rust).{0,100}cutover|(?is)cutover.{0,100}Phase 13.{0,100}(normal Rust work|normal work in Rust)') {
                    'AGENTS.md migration block must state Phase 13 onward is normal Rust work after cutover.'
                }
            }
        }
    }

    foreach ($file in 'README.md', 'LICENSE', '.gitignore') {
        if (-not (Test-Path -LiteralPath (Join-Path $root $file) -PathType Leaf)) {
            "Missing root file: $file"
        }
    }

    $license = Join-Path $root 'LICENSE'
    if ((Test-Path -LiteralPath $license -PathType Leaf) -and
        (Get-Content -Raw -LiteralPath $license) -notmatch 'Permission is hereby granted,\s+free of charge') {
        'LICENSE is missing the MIT permission grant.'
    }

    foreach ($dir in 'tests/fixtures', 'docs/adr',
        'legacy-cpp/core/include/stackpad', 'legacy-cpp/core/src', 'legacy-cpp/core/tests',
        'legacy-cpp/cli', 'legacy-cpp/app', 'legacy-cpp/tests/helpers/testhelper',
        'legacy-cpp/docs/proposals', 'legacy-cpp/docs/review-notes') {
        if (-not (Test-Path -LiteralPath (Join-Path $root $dir) -PathType Container)) {
            "Missing directory: $dir"
        }
    }

    foreach ($file in 'Cargo.toml', 'crates/stackpad-core/Cargo.toml',
        'crates/stackpad-cli/Cargo.toml', 'app/Cargo.toml',
        'tests/helpers/testhelper/Cargo.toml',
        'docs/migration/MIGRATION_PROGRESS.md', 'docs/migration/MAPPING.md') {
        if (-not (Test-Path -LiteralPath (Join-Path $root $file) -PathType Leaf)) {
            "Missing file: $file"
        }
    }

    $mappingPath = Join-Path $root 'docs/migration/MAPPING.md'
    if (Test-Path -LiteralPath $mappingPath -PathType Leaf) {
        $mapping = Get-Content -Raw -LiteralPath $mappingPath
        foreach ($path in
            'CMakeLists\.txt.{0,80}legacy-cpp/CMakeLists\.txt',
            'core/.{0,80}legacy-cpp/core/',
            'tests/helpers/.{0,80}legacy-cpp/tests/helpers/',
            'tests/fixtures/.{0,80}(shared|remains|remain)',
            '(proposals|review-notes).{0,80}legacy-cpp/docs/') {
            if ($mapping -notmatch "(?is)$path") {
                "MAPPING.md is missing path mapping: $($path -replace '\\\\.','.')"
            }
        }
    }

    $progressPath = Join-Path $root 'docs/migration/MIGRATION_PROGRESS.md'
    if (Test-Path -LiteralPath $progressPath -PathType Leaf) {
        $progress = Get-Content -Raw -LiteralPath $progressPath
        foreach ($criterion in
            'R0\.1', 'R0\.2', 'R0\.3', 'R0\.4', 'R0\.5', 'R0\.6', 'R0\.7',
            '(?is)Red.{0,80}evidence', '(?is)Green.{0,80}evidence',
            '(?is)132\s*/\s*132.{0,80}legacy.{0,30}test') {
            if ($progress -notmatch $criterion) {
                "MIGRATION_PROGRESS.md is missing required record: $criterion"
            }
        }
    }

    $cargoManifest = Join-Path $root 'Cargo.toml'
    if (Test-Path -LiteralPath $cargoManifest -PathType Leaf) {
        $metadataOutput = & cargo metadata --manifest-path $cargoManifest --no-deps --format-version 1 2>&1
        if ($LASTEXITCODE -ne 0) {
            "cargo metadata failed: $metadataOutput"
        }
        else {
            $metadata = $metadataOutput | ConvertFrom-Json
            $workspacePackages = $metadata.packages |
                Where-Object { $_.id -in $metadata.workspace_members }
            foreach ($package in 'stackpad-core', 'stackpad-cli', 'stackpad-app', 'stackpad-testhelper') {
                if ($package -notin $workspacePackages.name) {
                    "Missing Cargo workspace member: $package"
                }
            }
        }
    }

    if (Test-Path -LiteralPath (Join-Path $root '.gitignore') -PathType Leaf) {
        $probes = [ordered]@{
            'build/CMakeCache.txt' = $true
            'legacy-cpp/build/CMakeCache.txt' = $true
            'target/debug/stackpad' = $true
            'logs/stackpad.log' = $true
            'projects/example/.env' = $true
            'tests/fixtures/logs/example.log' = $false
        }
        foreach ($path in $probes.Keys) {
            git -C $root check-ignore --quiet --no-index -- $path
            if ($LASTEXITCODE -notin 0, 1) {
                "git check-ignore failed (exit $LASTEXITCODE); run in an initialized worktree."
                break
            }
            if (($LASTEXITCODE -eq 0) -ne $probes[$path]) {
                if ($probes[$path]) { "Expected ignored: $path" }
                else { "Expected visible to Git: $path" }
            }
        }
    }
)

if ($failures.Count -gt 0) {
    $failures | ForEach-Object { [Console]::Error.WriteLine($_) }
    exit 1
}

'Scaffold checks passed.'
