# 建置 Portable（zip）與 MSI 安裝版
#   pwsh -File scripts\build.ps1            完整建置（含測試）
#   pwsh -File scripts\build.ps1 -SkipTests
#   pwsh -File scripts\build.ps1 -OutputDir <資料夾>   改存到 dist 以外的資料夾
param([switch]$SkipTests, [string]$OutputDir)
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

function Step($msg) { Write-Host "`n=== $msg ===" -ForegroundColor Cyan }
function Check($what) { if ($LASTEXITCODE -ne 0) { throw "$what 失敗（結束代碼 $LASTEXITCODE）" } }

$Version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$Name = "pdfword-$Version"
$Dist = if ($OutputDir) { [IO.Path]::GetFullPath($OutputDir, $Root) } else { Join-Path $Root 'dist' }
$AppDir = Join-Path $Dist $Name
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$Zip = Join-Path $Dist "$Name-portable-x64.zip"
$Msi = Join-Path $Dist "$Name-x64.msi"
$Sums = Join-Path $Dist "$Name-SHA256SUMS.txt"
foreach ($path in $AppDir, $Zip, $Msi, $Sums) {
    if (Test-Path -LiteralPath $path) { throw "候選路徑已存在：$path" }
}

# 執行檔的錯誤訊息會附上原始碼路徑，改成相對名稱，不留下使用者資料夾與帳號。
# 以 --config 附加，保留 .cargo\config.toml 的其他 rustflags
$Remap = @("$env:USERPROFILE=~", "$Root=pdfword") | ForEach-Object { "'--remap-path-prefix=$_'" }
$CargoConfig = "target.x86_64-pc-windows-msvc.rustflags=[$($Remap -join ',')]"

if (-not $SkipTests) {
    Step "測試"
    cargo test --release --locked --offline --config $CargoConfig; Check 'cargo test'
}

Step "建置 release（lld-link）"
cargo build --release --locked --offline --bins --config $CargoConfig; Check 'cargo build'

Step "第三方授權聲明"
python -I (Join-Path $PSScriptRoot 'gen-notices.py'); Check 'gen-notices.py'
python -I (Join-Path $PSScriptRoot 'make-license-rtf.py'); Check 'make-license-rtf.py'

Step "整理程式資料夾 $AppDir"
New-Item -ItemType Directory -Force (Join-Path $AppDir 'licenses') | Out-Null
Copy-Item (Join-Path $TargetDir 'release\pdfword.exe') $AppDir
Copy-Item (Join-Path $TargetDir 'release\pdfword-cli.exe') $AppDir
Copy-Item LICENSE $AppDir
Copy-Item licenses\THIRD-PARTY-NOTICES.txt (Join-Path $AppDir 'licenses')
Copy-Item docs\使用說明.txt (Join-Path $AppDir 'USER-GUIDE.txt')
Copy-Item README.md, CHANGELOG.md $AppDir

# 確認執行檔不依賴 VC++ 執行階段，也不含本機路徑
foreach ($binary in 'pdfword.exe', 'pdfword-cli.exe') {
    $imports = & 'C:\Program Files\LLVM\bin\llvm-readobj.exe' --coff-imports (Join-Path $AppDir $binary)
    Check "檢查 $binary 匯入"
    $libraries = $imports | Select-String '^\s+Name: .+\.dll$'
    $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes((Join-Path $AppDir $binary)))
    foreach ($path in $env:USERPROFILE, $Root) {
        if ($text.Contains($path, [StringComparison]::OrdinalIgnoreCase)) { throw "$binary 含有本機路徑" }
    }
    if ($libraries -match 'VCRUNTIME|MSVCP|ucrtbase') { throw "$binary 依賴 VC++ 執行階段：$($libraries -join ', ')" }
}

Step "Portable zip"
Compress-Archive -Path $AppDir -DestinationPath $Zip

Step "MSI（WiX 7）"
wix build installer\pdfword.wxs -arch x64 -ext WixToolset.UI.wixext -culture en-US -acceptEula wix7 `
    -d "Version=$Version" -d "AppDir=$AppDir" -o $Msi
Check 'wix build'
Remove-Item (Join-Path $Dist "$Name-x64.wixpdb") -ErrorAction SilentlyContinue
Get-Item $Zip, $Msi | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $_.Name
} | Set-Content -LiteralPath $Sums -Encoding ascii

Step "完成"
Get-ChildItem $Zip, $Msi | Select-Object Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 2) } } | Format-Table -AutoSize
