param([Parameter(Mandatory)][string]$Binary)
$ErrorActionPreference='Stop'
$bytes=[IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Binary))
$text=[Text.Encoding]::UTF8.GetString($bytes)
# Search UTF-16LE at both alignments, including strings in Windows resources.
$wide=[Text.Encoding]::Unicode.GetString($bytes)
$odd=[Text.Encoding]::Unicode.GetString($bytes,1,$bytes.Length-1)
foreach($entry in @($env:USERPROFILE,$env:CARGO_HOME,(Split-Path $PSScriptRoot),'C:\Users\')) {
    if (!$entry -or $entry.Length -lt 4) {continue}
    foreach($path in @($entry,$entry.Replace('\','/'))){
        foreach($view in @($text,$wide,$odd)){
            if ($view.IndexOf($path,[StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw 'Private build path detected. Rebuild with scripts/public-build.ps1.'
            }
        }
    }
}
$pattern='-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----|github_pat_[a-zA-Z0-9_]{30,}|gh[pousr]_[a-zA-Z0-9]{32,}|AKIA[A-Z0-9]{16}|eyJ[\w-]{20,}\.[\w-]{20,}\.'
foreach($view in @($text,$wide,$odd)){
    if ($view -cmatch $pattern) {throw 'Potential secret in executable'}
}
$files=git -C (Split-Path $PSScriptRoot) ls-files
if ($LASTEXITCODE) {throw 'Cannot inspect git index'}
foreach($file in $files){
    if ($file -match '(^|/)(\.env($|\.)|\.context-mode/|\.codex/|target/|release/|webview/|cache/|oauth.*\.json$|.*secret.*\.json$|credentials.*\.json$|login-result.*\.json$|settings\.json$|dislikes\.json$)|\.(bin|db(-.*)?|sqlite.*|pdb|dmp|log|(?:key|dpapi)(?:\.[0-9a-f]{32}\.tmp)?|pk8|p8|pem|pfx|p12|bundle|zip|exe)$'){
        throw "Unexpected private or generated file in index: $file"
    }
}
git -C (Split-Path $PSScriptRoot) grep --cached -IlE -e 'BEGIN ([A-Z]+ )?PRIVATE KEY-----$|github_pat_[a-zA-Z0-9_]{30,}|gh[pousr]_[a-zA-Z0-9]{32,}|AKIA[A-Z0-9]{16}' -- .
if ($LASTEXITCODE -ne 1) {throw 'Review staged secret scan results'}
git -C (Split-Path $PSScriptRoot) diff --cached --check
if ($LASTEXITCODE) {throw 'Review staged changes'}
Write-Host 'Public file checks passed.'
