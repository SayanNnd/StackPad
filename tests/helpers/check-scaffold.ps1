$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$failures = @(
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

    foreach ($dir in 'core/include/stackpad', 'core/src', 'core/tests', 'cli', 'app/tests',
        'tests/fixtures', 'tests/helpers/testhelper', 'docs/adr', 'docs/proposals', 'docs/review-notes') {
        if (-not (Test-Path -LiteralPath (Join-Path $root $dir) -PathType Container)) {
            "Missing directory: $dir"
        }
    }

    if (Test-Path -LiteralPath (Join-Path $root '.gitignore') -PathType Leaf) {
        $probes = [ordered]@{
            'build/CMakeCache.txt' = $true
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
