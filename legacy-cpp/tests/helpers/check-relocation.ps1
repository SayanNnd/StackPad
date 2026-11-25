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
    foreach ($path in @(
        'legacy-cpp/CMakeLists.txt',
        'legacy-cpp/core/include/stackpad',
        'legacy-cpp/core/src',
        'legacy-cpp/core/tests',
        'legacy-cpp/cli',
        'legacy-cpp/app',
        'legacy-cpp/tests/helpers',
        'legacy-cpp/docs/proposals',
        'legacy-cpp/docs/review-notes',
        'tests/fixtures',
        'docs/adr',
        'AGENTS.md',
        'PLAN.md',
        'PROJECT_BRIEF.md',
        'README.md',
        'LICENSE',
        '.gitignore',
        'Cargo.toml',
        'crates/stackpad-core/Cargo.toml',
        'crates/stackpad-cli/Cargo.toml',
        'app/Cargo.toml',
        'tests/helpers/testhelper/Cargo.toml'
    )) {
        $kind = if ([IO.Path]::GetExtension($path) -or $path -in 'AGENTS.md', 'PLAN.md', 'PROJECT_BRIEF.md', 'README.md', 'LICENSE', '.gitignore') { 'Leaf' } else { 'Container' }
        if (-not (Test-Path -LiteralPath (Join-Path $root $path) -PathType $kind)) {
            "Missing expected $kind`: $path"
        }
    }
)

if ($failures.Count -gt 0) {
    $failures | ForEach-Object { [Console]::Error.WriteLine($_) }
    exit 1
}

'Relocation checks passed.'
