param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$Notices,
    [Parameter(Mandatory = $true)][string]$Destination
)

$ErrorActionPreference = 'Stop'
$expectedHash = 'd0e5ea55d46d0d28e5b55029f5a960b08751594634eb75e43652aeeb0082bcba' # Keep in sync with the tunnel executable and notice-version pins in stackpad-core and package-windows.ps1.
$temporary = $null

try {
    if (-not (Test-Path -LiteralPath $Executable -PathType Leaf)) { throw 'Executable is missing or is not a file.' }
    if (-not (Test-Path -LiteralPath $Notices -PathType Leaf)) { throw 'Notices file is missing or is not a file.' }

    $noticeBytes = [IO.File]::ReadAllBytes($Notices)
    if ($noticeBytes.Length -eq 0 -or [string]::IsNullOrWhiteSpace([Text.Encoding]::UTF8.GetString($noticeBytes))) {
        throw 'Notices file is blank.'
    }
    if ((Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash -ine $expectedHash) {
        throw 'Executable checksum does not match the pinned SHA-256 digest.'
    }

    $destinationPath = [IO.Path]::GetFullPath($Destination)
    if (Test-Path -LiteralPath $destinationPath) { throw 'Destination already exists.' }
    $parent = [IO.Path]::GetDirectoryName($destinationPath)
    if (-not (Test-Path -LiteralPath $parent -PathType Container)) { throw 'Destination parent directory does not exist.' }

    $temporary = Join-Path $parent ('.' + [IO.Path]::GetFileName($destinationPath) + '.stackpad-' + [guid]::NewGuid().ToString('N') + '.tmp')
    [void][IO.Directory]::CreateDirectory($temporary)
    $tunnel = Join-Path $temporary 'tunnel'
    [void][IO.Directory]::CreateDirectory($tunnel)
    $stagedExecutable = Join-Path $tunnel 'cloudflared.exe'
    $stagedNotices = Join-Path $tunnel 'THIRD-PARTY-NOTICES.txt'
    Copy-Item -LiteralPath $Executable -Destination $stagedExecutable
    [IO.File]::WriteAllBytes($stagedNotices, $noticeBytes)

    if ((Get-FileHash -LiteralPath $stagedExecutable -Algorithm SHA256).Hash -ine $expectedHash) {
        throw 'Staged executable checksum does not match the pinned SHA-256 digest.'
    }
    [IO.Directory]::Move($temporary, $destinationPath)
    $temporary = $null
    Write-Output "Staged pinned cloudflared files at '$destinationPath'."
    exit 0
}
catch {
    [Console]::Error.WriteLine("Staging failed: $($_.Exception.Message)")
    exit 1
}
finally {
    if ($temporary -and (Test-Path -LiteralPath $temporary)) {
        Remove-Item -LiteralPath $temporary -Recurse -Force -ErrorAction SilentlyContinue
    }
}
