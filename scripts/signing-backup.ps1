#requires -Version 7.4
param(
    [Parameter(Mandatory)][ValidateSet('Export','Verify','Restore')][string]$Action,
    [Parameter(Mandatory)][string]$Path
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot\signing-backup-core.ps1"
$root = [IO.Path]::GetFullPath((Split-Path $PSScriptRoot))
$public = Join-Path $root 'assets\update-p256.pub'
$local = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'SoundCloudRS-Signing\release-v1.dpapi'
$backup = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
if (!$backup.EndsWith('.key',[StringComparison]::OrdinalIgnoreCase)) { throw 'Ожидается файл .key' }
if ($Action -eq 'Export') {
    if ($backup.StartsWith("$root\",[StringComparison]::OrdinalIgnoreCase)) { throw 'Выберите папку вне репозитория.' }
    if ([IO.File]::Exists($backup)) { throw 'Файл уже существует. Выберите новое имя.' }
    if (![IO.File]::Exists($local)) { throw 'Локальный ключ отсутствует.' }
} elseif (![IO.File]::Exists($backup)) { throw 'Копия не найдена.' }
if ($Action -eq 'Restore' -and [IO.File]::Exists($local)) {
    throw 'Локальный ключ уже есть. Для проверки используйте Verify.'
}
Add-Type -AssemblyName System.Windows.Forms
[Windows.Forms.Application]::EnableVisualStyles()
$form = [Windows.Forms.Form]::new()
$form.Text = 'SoundCloud RS · Ключ подписи'
$form.Font = [Drawing.Font]::new('Segoe UI',10)
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.MinimizeBox = $false
$form.AutoScaleMode = 'Dpi'
$form.ClientSize = [Drawing.Size]::new(540,330)
$caption = @{Export='Создать копию';Verify='Проверить';Restore='Восстановить'}[$Action]
function Add-BackupControl($Type,$Text,$X,$Y,$Width,$Height) {
    $control = New-Object "System.Windows.Forms.$Type"
    $control.SetBounds($X,$Y,$Width,$Height)
    $control.Text=$Text
    $form.Controls.Add($control)
    return $control
}
$prompt = if ($Action -eq 'Export') { 'Придумайте пароль от 16 символов. Сохраните его отдельно от файла. Без пароля копию восстановить нельзя.' } else { 'Введите пароль от резервной копии ключа подписи.' }
$null = Add-BackupControl Label $prompt 20 16 500 55
$null = Add-BackupControl Label $backup 20 76 500 52
$first = Add-BackupControl TextBox '' 20 133 500 30
$first.UseSystemPasswordChar = $true
if ($Action -eq 'Export') {
    $null = Add-BackupControl Label 'Повторите пароль' 20 175 500 25
    $second = Add-BackupControl TextBox '' 20 204 500 30
    $second.UseSystemPasswordChar = $true
}
$cancel = Add-BackupControl Button 'Отмена' 208 267 110 40
$cancel.DialogResult = 'Cancel'
$ok = Add-BackupControl Button $caption 330 267 190 40
$ok.DialogResult = 'OK'
$form.AcceptButton=$ok
$form.CancelButton=$cancel
$form.Add_Shown({$form.Activate();[void]$first.Focus()})
try {
    while ($form.ShowDialog() -eq 'OK') {
        $password=$first.Text.ToCharArray()
        try {
            if ($Action -eq 'Export' -and ![string]::Equals($first.Text,$second.Text,[StringComparison]::Ordinal)) {
                throw 'Пароли не совпадают.'
            }
            Invoke-SigningBackup $Action $backup $local $public $password
            if ($Action -eq 'Export') {
                Invoke-SigningBackup Verify $backup $local $public $password
            }
            Write-Output "Success: $Action"
            return
        } catch {
            [void][Windows.Forms.MessageBox]::Show($_.Exception.Message,$form.Text,'OK','Warning')
        } finally {
            [Array]::Clear($password)
            $first.Clear()
            if ($Action -eq 'Export') { $second.Clear() }
        }
    }
    'Cancelled'
} finally { $form.Dispose() }
