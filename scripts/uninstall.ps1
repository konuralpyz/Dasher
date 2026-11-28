# Dasher'ı kaldırır. Öğe listesi (%LOCALAPPDATA%\Dasher\items.json) korunur.
$ErrorActionPreference = 'Stop'

$destination = Join-Path $env:LOCALAPPDATA 'Programs\Dasher'

Get-Process dasher -ErrorAction SilentlyContinue | Stop-Process -Force
Get-AppxPackage -Name Dasher.Shell | Remove-AppxPackage
$dll = Join-Path $destination 'dasher_shell.dll'
Get-Process dllhost -ErrorAction SilentlyContinue |
    Where-Object { $_.Modules.FileName -contains $dll } |
    Stop-Process -Force
Start-Sleep -Milliseconds 500

Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name Dasher -ErrorAction SilentlyContinue
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Dasher.lnk'
if (Test-Path -LiteralPath $shortcut) { Remove-Item -LiteralPath $shortcut }

# Yalnızca kurulumun koyduğu dosyalar silinir.
foreach ($name in 'dasher.exe', 'dasher_shell.dll', 'AppxManifest.xml', 'logo.png') {
    $file = Join-Path $destination $name
    if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file -Force }
}
if ((Test-Path -LiteralPath $destination) -and -not (Get-ChildItem -LiteralPath $destination -Force)) {
    Remove-Item -LiteralPath $destination
}
Write-Host 'Dasher kaldırıldı.'
