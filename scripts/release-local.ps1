# 本地构建并发 GitHub Release。
#
# 用法：
#   .\scripts\release-local.ps1 -Tag v0.6.77-yg.3
#
# 前置：已登录 gh（gh auth token 可用）；PATH 里有 llvm-mingw 与 cargo。
# 这个脚本只做三件事：cargo build → 复制到部署目录 → 上传 exe 到 Release。

param(
    [Parameter(Mandatory)][string]$Tag,
    [string]$Target = 'x86_64-pc-windows-gnu',
    [string]$DeployDir = 'D:\tools\daozai-dev',
    # 跳过编译，直接上传 target 里已有的 exe。
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\$Target\release\daozai.exe"

if (-not $SkipBuild) {
    Write-Host "==> 构建 $Tag ($Target)"
    Push-Location $root
    try {
        cargo "+stable-$Target" build --target $Target --release --features sdk-js --bin daozai `
            --config profile.release.lto=false `
            --config profile.release.codegen-units=16 `
            --config profile.release.strip=true `
            --config profile.release.opt-level=3
        if ($LASTEXITCODE) { throw '构建失败' }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "==> 跳过编译，直接上传已有产物"
}

if (-not (Test-Path -LiteralPath $exe)) { throw "找不到构建产物：$exe" }
$size = [math]::Round((Get-Item -LiteralPath $exe).Length / 1MB, 1)
Write-Host "==> 产物 $exe ($size MB)"

if (Test-Path -LiteralPath $DeployDir) {
    try {
        Copy-Item -LiteralPath $exe -Destination (Join-Path $DeployDir 'daozai.exe') -Force
        Write-Host "==> 已复制到 $DeployDir"
    } catch {
        Write-Warning "部署目录被占用（岛仔正在运行？），跳过复制：$($_.Exception.Message)"
    }
}

Write-Host "==> 上传到 Release $Tag"
$token = (& gh auth token 2>&1 | Select-Object -First 1).Trim()
if (-not $token) { throw '拿不到 gh token' }
$headers = @{ Authorization = "token $token"; 'User-Agent' = 'daozai-release'; Accept = 'application/vnd.github+json' }
$repo = 'shenglihalisen/xiaotang-daozai'
$proxy = 'http://127.0.0.1:7890'

try {
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/tags/$Tag" -Headers $headers -Proxy $proxy -SkipCertificateCheck -TimeoutSec 30
} catch {
    $body = @{ tag_name = $Tag; name = "岛仔 $Tag"; draft = $false; prerelease = $false; body = '本地构建' } | ConvertTo-Json
    $release = Invoke-RestMethod -Method Post -Uri "https://api.github.com/repos/$repo/releases" -Headers $headers -Body $body -ContentType 'application/json' -Proxy $proxy -SkipCertificateCheck -TimeoutSec 60
}

$assetName = "daozai-$Tag-windows-x64.exe"
$bytes = [IO.File]::ReadAllBytes($exe)
$uploaded = Invoke-RestMethod -Method Post -Uri "https://uploads.github.com/repos/$repo/releases/$($release.id)/assets?name=$assetName" -Headers $headers -Body $bytes -ContentType 'application/octet-stream' -Proxy $proxy -SkipCertificateCheck -TimeoutSec 900
Write-Host "==> 已上传 $($uploaded.name) ($([math]::Round($uploaded.size / 1MB, 1)) MB)"
Write-Host "==> $($release.html_url)"
