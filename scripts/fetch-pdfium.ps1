# 下載固定版本的 PDFium（bblanchon/pdfium-binaries）到 vendor\pdfium，並驗證 SHA-256
# 固定 PDFium 二進位檔，並以既有 pdfium_8125 繫結執行相容回歸。
param(
    [switch]$Force
)
$ErrorActionPreference = 'Stop'

$Tag     = 'chromium/8206'
$Asset   = 'pdfium-win-x64.tgz'
$Sha256  = '6b24b1d1247e2471ef90042546ec8500bffc3d6948b03c367bc148e87dd45489'
$DllSha256 = '6cf559f7cfc9b780802a2416494b3b3043f67be8e09b08037a3b35e6a7002f8b'
$Root    = Split-Path -Parent $PSScriptRoot
$Dest    = Join-Path $Root 'vendor\pdfium'
$Dll     = Join-Path $Dest 'pdfium.dll'

if ((Test-Path $Dll) -and -not $Force) {
    if ((Get-FileHash -LiteralPath $Dll -Algorithm SHA256).Hash -ne $DllSha256) {
        throw "既有 PDFium DLL 與 $Tag 的指紋不同。確認後可用 -Force 重新取得。"
    }
    Write-Host "PDFium 已存在：$Dll（用 -Force 重新下載）"
    exit 0
}

$Tmp = Join-Path ([IO.Path]::GetTempPath()) ("pdfium-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $Tmp | Out-Null
try {
    $Tgz = Join-Path $Tmp $Asset
    $Url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$([uri]::EscapeDataString($Tag))/$Asset"
    Write-Host "下載 $Url"
    Invoke-WebRequest -Uri $Url -OutFile $Tgz -UseBasicParsing

    $Actual = (Get-FileHash $Tgz -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Sha256) {
        throw "SHA-256 不符：預期 $Sha256，實際 $Actual"
    }

    # 用 Windows 內建的 bsdtar；從 Git Bash 執行時 PATH 會先找到 GNU tar，它會把 C: 當成遠端主機
    $Tar = 'C:\Windows\System32\tar.exe'
    if (-not (Test-Path $Tar)) { throw "找不到 $Tar（需要 Windows 10 1803 以上內建的 tar）" }
    & $Tar -xzf $Tgz -C $Tmp
    if ($LASTEXITCODE -ne 0) { throw "解壓縮失敗" }
    if ((Get-FileHash -LiteralPath (Join-Path $Tmp 'bin\pdfium.dll') -Algorithm SHA256).Hash -ne $DllSha256) {
        throw "PDFium DLL SHA-256 不符"
    }

    New-Item -ItemType Directory -Force -Path (Join-Path $Dest 'licenses') | Out-Null
    Copy-Item (Join-Path $Tmp 'bin\pdfium.dll') $Dest -Force
    Copy-Item (Join-Path $Tmp 'LICENSE') (Join-Path $Dest 'LICENSE') -Force
    Copy-Item (Join-Path $Tmp 'VERSION') (Join-Path $Dest 'VERSION') -Force
    Copy-Item (Join-Path $Tmp 'licenses\*') (Join-Path $Dest 'licenses') -Force
    Write-Host "完成：$Dll"
}
finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}
