param(
    [string]$OutDir = "L:\pack\TelaStudio-Portable",
    [string]$TelaRuntimeSrc = "L:\pack\tela\runtime",
    [string]$FfmpegBinDir = "C:\ffmpeg\bin",
    [string]$PreviewTaeSrc = "L:\pack\tela\models\vae_approx\taeh3_decoder_int8.safetensors",
    [switch]$SkipBuild,
    [switch]$Archive
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

Write-Host "==> TELA Studio 便携整合包构建开始" -ForegroundColor Cyan
Write-Host "    源码目录: $RepoRoot"
Write-Host "    输出目录: $OutDir"

if (-not $SkipBuild) {
    Push-Location $RepoRoot
    try {
        Write-Host "==> [1/3] 前端 TypeScript 检查与生产构建 (pnpm build)..." -ForegroundColor Yellow
        pnpm build
        if ($LASTEXITCODE -ne 0) { throw "pnpm build 失败" }

        Write-Host "==> [2/3] Rust Tauri Release 二进制编译 (启用 custom-protocol 内嵌前端)..." -ForegroundColor Yellow
        cargo build --release --features custom-protocol --manifest-path "src-tauri\Cargo.toml"
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败" }
    } finally {
        Pop-Location
    }
}

$ExeSrc = Join-Path $RepoRoot "src-tauri\target\release\tela-studio.exe"
if (-not (Test-Path $ExeSrc)) {
    throw "未找到编译后的可执行文件: $ExeSrc"
}

Write-Host "==> [3/3] 组装绿色免安装整合包目录..." -ForegroundColor Yellow

# 创建目录骨架
$dirs = @(
    $OutDir,
    (Join-Path $OutDir "runtime\tela\bin"),
    (Join-Path $OutDir "runtime\tela\assets"),
    (Join-Path $OutDir "runtime\tela\presets"),
    (Join-Path $OutDir "runtime\ffmpeg"),
    (Join-Path $OutDir "models\diffusion_models"),
    (Join-Path $OutDir "models\text_encoders"),
    (Join-Path $OutDir "models\vae"),
    (Join-Path $OutDir "models\vae_approx"),
    (Join-Path $OutDir "models\upscale_models"),
    (Join-Path $OutDir "models\latent_upscale_models"),
    (Join-Path $OutDir "models\loras"),
    (Join-Path $OutDir "models\refmods"),
    (Join-Path $OutDir "models\plato_keys"),
    (Join-Path $OutDir "models\dials"),
    (Join-Path $OutDir "projects"),
    (Join-Path $OutDir "outputs"),
    (Join-Path $OutDir "data\cache"),
    (Join-Path $OutDir "data\spill"),
    (Join-Path $OutDir "data\live_preview"),
    (Join-Path $OutDir "data\logs")
)
foreach ($d in $dirs) {
    New-Item -ItemType Directory -Force -Path $d | Out-Null
}

# 1. 复制主程序与便携标记
Copy-Item -Path $ExeSrc -Destination (Join-Path $OutDir "TelaStudio.exe") -Force
Set-Content -Path (Join-Path $OutDir "portable.flag") -Value "portable=true" -Encoding ASCII

# 2. 复制 TELA 最小化运行时（自动跳过 140MB 未使用的 tela.dll / include / lib）
if (-not (Test-Path (Join-Path $TelaRuntimeSrc "bin\tela.exe"))) {
    throw "未找到 TELA 运行时: $TelaRuntimeSrc"
}
$telaBinFiles = @(
    "tela.exe",
    "cudart64_13.dll",
    "cublasLt64_13.dll",
    "avcodec-59.dll",
    "avformat-59.dll",
    "avutil-57.dll"
)
foreach ($f in $telaBinFiles) {
    $src = Join-Path $TelaRuntimeSrc "bin\$f"
    if (Test-Path $src) {
        Copy-Item -Path $src -Destination (Join-Path $OutDir "runtime\tela\bin\$f") -Force
    }
}

# 复制 assets 与 presets（先清目标再拷贝，避免 Copy-Item 摊平目录）
foreach ($sub in @("assets", "presets")) {
    $dstSub = Join-Path $OutDir "runtime\tela\$sub"
    if (Test-Path $dstSub) { Remove-Item -Path $dstSub -Recurse -Force }
    Copy-Item -Path (Join-Path $TelaRuntimeSrc $sub) -Destination $dstSub -Recurse -Force
}

# 复制合规许可证与第三方声明（BSL 1.1 必须保留）
foreach ($lic in @("LICENSE", "LICENSE.LGPL-2.1", "THIRD_PARTY_NOTICES.txt")) {
    $src = Join-Path $TelaRuntimeSrc $lic
    if (Test-Path $src) {
        Copy-Item -Path $src -Destination (Join-Path $OutDir "runtime\tela\$lic") -Force
    }
}

# 3. 复制便携 FFmpeg / FFprobe
foreach ($ff in @("ffmpeg.exe", "ffprobe.exe")) {
    $src = Join-Path $FfmpegBinDir $ff
    if (Test-Path $src) {
        Copy-Item -Path $src -Destination (Join-Path $OutDir "runtime\ffmpeg\$ff") -Force
    } else {
        Write-Warning "未找到 $src，导出成片功能需手动补入 runtime\ffmpeg\$ff"
    }
}

# 4. 预置 10MB 实时预览小权重（如果存在），让轻装包开箱即带实时预览
if (Test-Path $PreviewTaeSrc) {
    Copy-Item -Path $PreviewTaeSrc -Destination (Join-Path $OutDir "models\vae_approx\taeh3_decoder_int8.safetensors") -Force
}

# 5. 写入简明中文使用说明
$readme = @"
============================================================
  TELA Studio 绿色便携版（解压即用）
============================================================

一、快速开始
1. 请将本文件夹解压到非 C 盘目录（建议全英文路径，例如 D:\TelaStudio）。
2. 双击根目录下的「TelaStudio.exe」即可启动，无需命令行、无需安装 Python。
3. 首次启动会自动检测显卡显存并推荐最适合的模型档位：
   - 如果你电脑中已有 ComfyUI 模型目录，可直接点击「关联已有模型目录」零复制复用；
   - 否则点击「模型中心」一键高速下载推荐模型包（支持断点续传与 SHA256 校验）。

二、硬件要求
- 显卡：NVIDIA RTX 30 / 40 / 50 系列（显存 6 GB 及以上，24 GB 畅享 INT8 满血版）
- 驱动：请确保 NVIDIA 显卡驱动已更新至支持 CUDA 13 的较新版本
- 系统：Windows 10 / 11 64 位（若极老系统提示缺 WebView2，安装微软官方 Edge WebView2 运行时即可）

三、目录说明（所有缓存与工程均保存在本目录内，不污染 C 盘）
- models\    模型权重主目录
- projects\  导演分镜工程与素材文件
- outputs\   导出的完整成片 MP4
- data\      配置、缓存与运行日志
- runtime\   内置 TELA 推理引擎、FFmpeg 及开源许可声明（请勿删除）
"@
[IO.File]::WriteAllText((Join-Path $OutDir "使用说明.txt"), $readme, [Text.UTF8Encoding]::new($true))

$exeSizeMb = [math]::Round((Get-Item (Join-Path $OutDir "TelaStudio.exe")).Length / 1MB, 2)
$totalBytes = (Get-ChildItem -Path $OutDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
$totalMb = [math]::Round($totalBytes / 1MB, 1)

Write-Host "==> 便携整合包组装完成！" -ForegroundColor Green
Write-Host "    主程序大小: $exeSizeMb MB"
Write-Host "    整合包总大小（轻装未含大模型）: $totalMb MB"
Write-Host "    目录位置: $OutDir"

if ($Archive) {
    $sevenZip = Get-Command 7zr, 7z -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $sevenZip) {
        Write-Warning "未找到 7zr/7z 命令，跳过压缩步骤"
    } else {
        $archivePath = "$OutDir.7z"
        if (Test-Path $archivePath) { Remove-Item $archivePath -Force }
        Write-Host "==> 正在压缩为 $archivePath ..." -ForegroundColor Yellow
        & $sevenZip.Source a -t7z -mx=5 $archivePath $OutDir
        Write-Host "==> 压缩完成: $archivePath" -ForegroundColor Green
    }
}
