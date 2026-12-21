# Windows PowerShell 7. The private key never enters the checkout.
param([switch]$Initialize,[string]$Binary)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dir=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'SoundCloudRS-Signing'
$file=Join-Path $dir 'release-v1.dpapi'
$public=Join-Path $root 'assets/update-p256.pub'
$key=[Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
try {
    if($Initialize) {
        if((Test-Path $file) -or (Test-Path $public)){throw 'Key already exists'}
        New-Item -ItemType Directory -Force $dir|Out-Null
        $raw=$key.ExportPkcs8PrivateKey()
        try {
            [IO.File]::WriteAllBytes($file,[Security.Cryptography.ProtectedData]::Protect($raw,$null,'CurrentUser'))
        } finally {[Array]::Clear($raw)}
        $q=$key.ExportParameters($false).Q
        [IO.File]::WriteAllBytes($public,[byte[]](@(4)+$q.X+$q.Y))
        return
    }
    $raw=[Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($file),$null,'CurrentUser')
    try {$consumed=0;$key.ImportPkcs8PrivateKey($raw,[ref]$consumed)} finally {[Array]::Clear($raw)}
    $q=$key.ExportParameters($false).Q
    if([Convert]::ToHexString([byte[]](@(4)+$q.X+$q.Y)) -ne [Convert]::ToHexString([IO.File]::ReadAllBytes($public))){throw 'Wrong release key'}
    $path=(Resolve-Path -LiteralPath $Binary).Path
    $name=Split-Path $path -Leaf
    if($name -cnotmatch '^SoundCloudRS-\d+\.\d+\.\d+-portable\.exe$'){throw 'Expected versioned portable exe'}
    $digest=(Get-FileHash -LiteralPath $path).Hash.ToLowerInvariant()
    $msg=[Text.Encoding]::ASCII.GetBytes("$name $digest")
    $sig=$key.SignData($msg,[Security.Cryptography.HashAlgorithmName]::SHA256,[Security.Cryptography.DSASignatureFormat]::IeeeP1363FixedFieldConcatenation)
    [IO.File]::WriteAllBytes("$path.sig",$sig)
} finally {$key.Dispose()}
