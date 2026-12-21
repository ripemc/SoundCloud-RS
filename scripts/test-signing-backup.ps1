#requires -Version 7.4
$ErrorActionPreference='Stop'
. "$PSScriptRoot\signing-backup-core.ps1"
$dir = [IO.Directory]::CreateTempSubdirectory('sc-key-test-').FullName
$local = Join-Path $dir 'original.dpapi'
$copy = Join-Path $dir 'new.dpapi'
$pub = Join-Path $dir 'test.pub'
$backup = Join-Path $dir 'copy.key'
$key = [Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
$pass = ('Тест-'+[guid]::NewGuid().ToString()).ToCharArray()
function Assert-SigningFailure([scriptblock]$Operation) {
    try { & $Operation } catch { return }
    throw 'Expected refusal'
}
try {
    $q=$key.ExportParameters($false).Q
    [IO.File]::WriteAllBytes($pub,[byte[]](@(4)+$q.X+$q.Y))
    [IO.File]::WriteAllBytes($local,[Security.Cryptography.ProtectedData]::Protect($key.ExportPkcs8PrivateKey(),$null,'CurrentUser'))
    Invoke-SigningBackup Export $backup $local $pub $pass
    Invoke-SigningBackup Verify $backup $local $pub $pass
    Assert-SigningFailure { Invoke-SigningBackup Restore $backup $copy $pub 'wrong'.ToCharArray() }
    Assert-SigningFailure { Invoke-SigningBackup Restore $backup $copy "$PSScriptRoot\..\assets\update-p256.pub" $pass }
    Invoke-SigningBackup Restore $backup $copy $pub $pass
    $digest = (Get-FileHash $copy).Hash
    Assert-SigningFailure { Invoke-SigningBackup Restore $backup $copy $pub $pass }
    Assert-SigningFailure { Invoke-SigningBackup Export $backup $copy $pub $pass }
    if ($digest -ne (Get-FileHash $copy).Hash) { throw 'Existing key changed' }
    [IO.File]::Delete($backup)
    Invoke-SigningBackup Export $backup $copy $pub $pass
    $data=[IO.File]::ReadAllBytes($backup)
    $data[-1]=$data[-1] -bxor 1
    [IO.File]::WriteAllBytes($backup,$data)
    Assert-SigningFailure { Invoke-SigningBackup Verify $backup $copy $pub $pass }
    'Signing backup tests passed'
} finally {
    $key.Dispose()
    [Array]::Clear($pass)
    foreach ($path in @($backup,$local,$pub,$copy)) { [IO.File]::Delete($path) }
    [IO.Directory]::Delete($dir)
}