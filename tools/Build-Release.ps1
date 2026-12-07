<#
.SYNOPSIS
    Builds the Resik release archive.
.DESCRIPTION
    Builds resik.exe with `cargo build --release --locked` in rust/, then
    packages it with LICENSE and README.md into dist/resik-<version>.zip, where
    <version> is the package version in rust/Cargo.toml. Prints the archive
    path and its SHA-256 hash. Refuses pre-release versions and an existing
    archive.

    Neither the executable nor the archive is byte-for-byte reproducible, so
    the published hash must always be computed from the exact file uploaded
    to the GitHub Release.
.PARAMETER Toolchain
    A rustup toolchain to build with, such as stable-x86_64-pc-windows-gnu on
    a machine without the MSVC linker. The default toolchain is used if empty.
#>
[CmdletBinding()]
param(
    [string] $OutputDirectory = (Join-Path (Split-Path -Parent $PSScriptRoot) 'dist'),
    [string] $Toolchain = ''
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$crateRoot = Join-Path $repoRoot 'rust'

# The first `version = "..."` line is the [package] version.
$manifest = Get-Content -LiteralPath (Join-Path $crateRoot 'Cargo.toml')
$versionLine = $manifest | Where-Object { $_ -match '^\s*version\s*=\s*"([^"]*)"' } | Select-Object -First 1
if (-not $versionLine) {
    throw 'No package version found in rust/Cargo.toml.'
}
$version = ([regex]::Match($versionLine, '"([^"]*)"')).Groups[1].Value
if ($version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Refusing to build a release from non-release version '$version'."
}

New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
$archivePath = Join-Path $OutputDirectory "resik-$version.zip"
if (Test-Path -LiteralPath $archivePath) {
    throw "Archive already exists: $archivePath. Remove it first if you intend to rebuild."
}

$cargoArgs = @()
if ($Toolchain) { $cargoArgs += "+$Toolchain" }
$cargoArgs += @('build', '--release', '--locked')
Push-Location -LiteralPath $crateRoot
try {
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }
}
finally {
    Pop-Location
}

$exePath = Join-Path $crateRoot 'target\release\resik.exe'
$reported = & $exePath --version
if ("$reported" -cne "resik $version") {
    throw "The built resik.exe reports '$reported', expected 'resik $version'."
}

# Stage the files so the archive root contains resik.exe directly.
$staging = Join-Path ([System.IO.Path]::GetTempPath()) ("resik-build-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $staging | Out-Null
try {
    Copy-Item -LiteralPath $exePath -Destination $staging
    Copy-Item -LiteralPath (Join-Path $repoRoot 'LICENSE') -Destination $staging
    Copy-Item -LiteralPath (Join-Path $repoRoot 'README.md') -Destination $staging
    Compress-Archive -Path (Join-Path $staging '*') -DestinationPath $archivePath
}
finally {
    Remove-Item -LiteralPath $staging -Recurse -Force
}

$hash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
[pscustomobject]@{
    Version = $version
    Path    = $archivePath
    SHA256  = $hash
}
