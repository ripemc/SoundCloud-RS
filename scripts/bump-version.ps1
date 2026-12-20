param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [switch]$Commit,
    [switch]$Tag
)

# Bump Cargo.toml/Cargo.lock version, add a CHANGELOG section, optionally commit and tag.
# Usage:
#   .\scripts\bump-version.ps1 patch
#   .\scripts\bump-version.ps1 minor -Commit -Tag
#   .\scripts\bump-version.ps1 1.2.3 -Commit -Tag

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $root

$cargo = Get-Content Cargo.toml -Raw -Encoding UTF8
$m = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $m.Success) { throw "version not found in Cargo.toml" }
$current = $m.Groups[1].Value
$parts = $current.Split(".")
if ($parts.Count -lt 3) { throw "unexpected current version: $current" }
$major = [int]$parts[0]; $minor = [int]$parts[1]; $patch = [int]$parts[2]

switch ($Version.ToLowerInvariant()) {
    "major" { $major++; $minor = 0; $patch = 0; $next = "$major.$minor.$patch" }
    "minor" { $minor++; $patch = 0; $next = "$major.$minor.$patch" }
    "patch" { $patch++; $next = "$major.$minor.$patch" }
    default {
        if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "version must be X.Y.Z or major|minor|patch" }
        $next = $Version
    }
}
if ($next -eq $current) { throw "version is already $current" }

$cargo = $cargo -replace '(?m)^version\s*=\s*"[^"]+"', "version = `"$next`""
function Write-Utf8NoBom([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}
Write-Utf8NoBom (Join-Path $root "Cargo.toml") $cargo

$lockPath = Join-Path $root "Cargo.lock"
if (Test-Path $lockPath) {
    $lock = Get-Content $lockPath -Raw -Encoding UTF8
    $lock = [regex]::Replace($lock, '(name = "soundcloud-rs"\r?\nversion = ")[^"]+(")', "`${1}$next`${2}")
    Write-Utf8NoBom $lockPath $lock
}

$date = Get-Date -Format "yyyy-MM-dd"
$changelogPath = Join-Path $root "CHANGELOG.md"
if (Test-Path $changelogPath) {
    $cl = Get-Content $changelogPath -Raw -Encoding UTF8
    $header = "## [Unreleased]"
    $idx = $cl.IndexOf($header)
    if ($idx -ge 0) {
        $after = $idx + $header.Length
        $nextIdx = $cl.IndexOf("## [", $after)
        if ($nextIdx -lt 0) { $nextIdx = $cl.Length }
        $section = "`n`n## [$next] - $date`n`n"
        $cl = $cl.Substring(0, $after) + $section + $cl.Substring($after).TrimStart()
        # Ensure Unreleased stays separated from the previous content.
        $cl = $cl -replace "(## \[Unreleased\])\r?\n\r?\n## \[", "`$1`n`n## ["
        Write-Utf8NoBom $changelogPath $cl
    }
}

Write-Host "version: $current -> $next"

if ($Commit) {
    git add Cargo.toml Cargo.lock CHANGELOG.md
    git commit -m "Release v$next"
    if ($LASTEXITCODE -ne 0) { throw "git commit failed" }
    Write-Host "commit: $(git rev-parse --short HEAD)"
}
if ($Tag) {
    git tag -a "v$next" -m "SoundCloud RS v$next"
    if ($LASTEXITCODE -ne 0) { throw "git tag failed" }
    Write-Host "tag:    v$next"
}
if (-not $Commit) {
    Write-Host "next:   проверьте CHANGELOG.md, затем закоммитьте и поставьте тег v$next"
}
