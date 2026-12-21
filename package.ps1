param([switch]$SignUpdate)
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
$hash=git rev-parse --short=7 HEAD
if ($LASTEXITCODE -or !$hash) {throw 'Missing Git HEAD'}
$changes=git status --porcelain
if ($LASTEXITCODE -or $changes) {throw 'Commit or remove pending changes before packaging.'}
$version=(Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if ($version -notmatch '^\d+\.\d+\.\d+$') {throw 'Unexpected version'}
& .\scripts\public-build.ps1
$binary='target/release/soundcloud-rs.exe'
& .\scripts\check-public.ps1 -Binary $binary
if ((Get-Item $binary).VersionInfo.ProductVersion -ne $version) {throw 'Wrong EXE version'}
$dist='release/SoundCloudRS'
New-Item $dist -ItemType Directory -Force | Out-Null
if ((Get-Item $dist).Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'Unexpected staging link'}
$docs=@('README.md','CHANGELOG.md','LICENSE','SECURITY.md','THIRD_PARTY_LICENSES.md','docs/home.png')
$files=@('soundcloud-rs.exe','version.txt')+$docs
# Only retire the previous packaging script's copy of the agent guide.
if (Test-Path "$dist/AGENTS.md") {Remove-Item -LiteralPath "$dist/AGENTS.md"}
New-Item "$dist/docs" -ItemType Directory -Force | Out-Null
Copy-Item $binary "$dist/soundcloud-rs.exe" -Force
foreach ($file in $docs) {Copy-Item -LiteralPath $file -Destination "$dist/$file" -Force}
[IO.File]::WriteAllLines((Join-Path $PWD "$dist/version.txt"),@("SoundCloud RS $version","commit: $hash"),[Text.UTF8Encoding]::new($false))
$portable="release/SoundCloudRS-$version-portable.exe"
Copy-Item $binary $portable -Force
Copy-Item $binary 'release/SoundCloudRS-Portable.exe' -Force
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip="release/SoundCloudRS-$version-win64.zip"
$archive=[IO.Compression.ZipFile]::Open((Join-Path $PWD "$zip.tmp"),'Create')
try {
    foreach ($file in $files) {
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive,(Join-Path $PWD "$dist/$file"),$file)
    }
} finally {$archive.Dispose()}
Move-Item -LiteralPath "$zip.tmp" -Destination $zip -Force
$artifacts=@($portable,$zip)
if ($SignUpdate) {
    & .\scripts\sign-update.ps1 -Binary $portable
    $artifacts+="$portable.sig"
}
$checksums=foreach ($path in $artifacts) {
    "$((Get-FileHash $path -Algorithm SHA256).Hash.ToLowerInvariant())  $(Split-Path $path -Leaf)"
}
Set-Content release/SHA256SUMS.txt $checksums -Encoding ascii
$checksums
