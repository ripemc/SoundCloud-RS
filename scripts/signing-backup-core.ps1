#requires -Version 7.4
# Internal helpers. The caller supplies the pinned public key path.
function Assert-ReleaseSigner($Signer, [string]$Public) {
    $q = $Signer.ExportParameters($false).Q
    $expected = [IO.File]::ReadAllBytes($Public)
    if ($expected.Length -ne 65 -or [Convert]::ToHexString([byte[]](@(4)+$q.X+$q.Y)) -cne [Convert]::ToHexString($expected)) {
        throw 'Ключ не соответствует публичному ключу плеера.'
    }
}

function Write-NewSigningFile([string]$Path, [byte[]]$Bytes) {
    $tmp = "$Path.$([guid]::NewGuid().ToString('N')).tmp"
    $stream = [IO.File]::Open($tmp,'CreateNew','Write','None')
    try {
        try {
            $stream.Write($Bytes,0,$Bytes.Length)
            $stream.Flush($true)
        } finally { $stream.Dispose() }
        [IO.File]::Move($tmp,$Path,$false)
    } finally { [IO.File]::Delete($tmp) }
}

function Invoke-SigningBackup {
    param(
        [ValidateSet('Export','Restore','Verify')][string]$Action,
        [string]$Path, [string]$Local, [string]$Public, [char[]]$Password
    )
    $ErrorActionPreference = 'Stop'
    if (!$Password.Length) { throw 'Пустой пароль.' }
    $signer = [Security.Cryptography.ECDsa]::Create()
    $check = [Security.Cryptography.ECDsa]::Create()
    try {
        $count = 0
        if ($Action -eq 'Export') {
            if ($Password.Length -lt 16) { throw 'Введите не менее 16 символов.' }
            $raw = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($Local),$null,'CurrentUser')
            try {
                $signer.ImportPkcs8PrivateKey($raw,[ref]$count)
                if ($count -ne $raw.Length) { throw 'Некорректный локальный ключ.' }
            } finally { [Array]::Clear($raw) }
            Assert-ReleaseSigner $signer $Public
            $pbe = [Security.Cryptography.PbeParameters]::new('Aes256Cbc','SHA256',600000)
            $sealed = $signer.ExportEncryptedPkcs8PrivateKey($Password,$pbe)
        } else {
            if ([IO.FileInfo]::new($Path).Length -gt 16384) { throw 'Слишком большой файл ключа.' }
            $sealed = [IO.File]::ReadAllBytes($Path)
        }
        try { $check.ImportEncryptedPkcs8PrivateKey($Password,$sealed,[ref]$count) }
        catch { throw 'Неверный пароль или повреждённый файл.' }
        if ($count -ne $sealed.Length) { throw 'Лишние данные в файле ключа.' }
        Assert-ReleaseSigner $check $Public
        # Prove possession of the matching private key without signing a package.
        $challenge = [Security.Cryptography.RandomNumberGenerator]::GetBytes(32)
        $sha = [Security.Cryptography.HashAlgorithmName]::SHA256
        if (!$check.VerifyData($challenge,$check.SignData($challenge,$sha),$sha)) {
            throw 'Проверка подписи не пройдена.'
        }
        if ($Action -eq 'Export') {
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path))
            Write-NewSigningFile $Path $sealed
        } elseif ($Action -eq 'Restore') {
            $raw = $check.ExportPkcs8PrivateKey()
            try { $protected = [Security.Cryptography.ProtectedData]::Protect($raw,$null,'CurrentUser') }
            finally { [Array]::Clear($raw) }
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Local))
            Write-NewSigningFile $Local $protected
        }
    } finally {
        $check.Dispose()
        $signer.Dispose()
    }
}