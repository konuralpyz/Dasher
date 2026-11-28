# Dasher'ı derler, %LOCALAPPDATA%\Programs\Dasher içine kurar ve sağ tık menüsünü kaydeder.
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $env:LOCALAPPDATA 'Programs\Dasher'
$executable = Join-Path $destination 'dasher.exe'

$unlock = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' -ErrorAction SilentlyContinue
if ($unlock.AllowDevelopmentWithoutDevLicense -ne 1) {
    Write-Host 'Geliştirici Modu kapalı. Sağ tık menüsü için bir kez açılması gerekiyor:'
    Write-Host '  Ayarlar > Sistem > Geliştiriciler için (veya Gelişmiş) > Geliştirici Modu: Açık'
    Write-Host 'Açtıktan sonra bu betiği yeniden çalıştırın.'
    exit 1
}

Push-Location $root
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'Derleme başarısız.' }
    $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
} finally {
    Pop-Location
}
$release = Join-Path $metadata.target_directory 'release'

# Çalışan kopyayı ve eski paketi kaldır.
Get-Process dasher -ErrorAction SilentlyContinue | Stop-Process -Force
Get-AppxPackage -Name Dasher.Shell | Remove-AppxPackage
# Menü bileşenini yüklemiş dllhost süreci DLL'i kilitli tutar.
$dll = Join-Path $destination 'dasher_shell.dll'
Get-Process dllhost -ErrorAction SilentlyContinue |
    Where-Object { $_.Modules.FileName -contains $dll } |
    Stop-Process -Force
Start-Sleep -Milliseconds 500

New-Item -ItemType Directory -Force $destination | Out-Null
Copy-Item (Join-Path $release 'dasher.exe') $destination -Force
Copy-Item (Join-Path $release 'dasher_shell.dll') $destination -Force
Copy-Item (Join-Path $root 'package\AppxManifest.xml') $destination -Force
Copy-Item (Join-Path $root 'package\logo.png') $destination -Force

Add-AppxPackage -Register (Join-Path $destination 'AppxManifest.xml') -ExternalLocation $destination

# "Çıkış"tan sonra yeniden açabilmek için Başlat menüsü kısayolu.
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Dasher.lnk'))
$shortcut.TargetPath = $executable
$shortcut.WorkingDirectory = $destination
$shortcut.Save()

# İlk kurulumda hazır iki komut.
if (-not (Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'Dasher\items.json'))) {
    $desktop = [Environment]::GetFolderPath('Desktop')
    $presets = @(
        @('notz', (Join-Path $desktop 'notez'), 'npx expo start'),
        @('MyFantasticBrush', (Join-Path $desktop 'MyFantasticBrush AI\MyFantasticBrush'), 'npx expo start --go --port 8083')
    )
    foreach ($preset in $presets) {
        # Boru, pencere uygulamasının bitmesini bekletir.
        & $executable --add-command $preset[0] $preset[1] $preset[2] | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "Hazır öğe eklenemedi: $($preset[0])" }
    }
}

# Explorer üzerinden başlatılır: bu terminalin ortam değişkenleri komutlara geçmesin.
Start-Process explorer.exe "`"$executable`""
Write-Host "Dasher kuruldu: $destination"
