param(
    [ValidateSet("Lite", "Full", "Both")]
    [string]$Edition = "Lite",
    [string]$LiteOutDir = "L:\pack\TelaStudio-Portable",
    [string]$FullOutDir = "L:\pack\TelaStudio-Portable-Full",
    [string]$OutDir = "",
    [string]$TelaRuntimeSrc = "L:\pack\tela\runtime",
    [string]$FfmpegBinDir = "C:\ffmpeg\bin",
    [string[]]$ModelSearchRoots = @("L:\pack\tela\models", "L:\ai_models", "L:\pack\PIXLAB_RICK_V6\ComfyUI\models"),
    [switch]$SkipBuild,
    [switch]$CleanRuntimeData,
    [switch]$Archive,
    [int]$ArchiveVolumeGB = 0
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

# 兼容旧调用方式：传了 -OutDir 且未显式用 Both 时覆盖对应目录
if (-not [string]::IsNullOrWhiteSpace($OutDir)) {
    if ($Edition -eq "Full") { $FullOutDir = $OutDir }
    else { $LiteOutDir = $OutDir }
}

Write-Host "==> TELA Studio 便携整合包构建开始 (Edition=$Edition)" -ForegroundColor Cyan
Write-Host "    源码目录: $RepoRoot"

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
if (-not (Test-Path (Join-Path $TelaRuntimeSrc "bin\tela.exe"))) {
    throw "未找到 TELA 运行时: $TelaRuntimeSrc"
}

function Find-ModelSource {
    param(
        [string[]]$CandidateRelPaths,
        [long]$ExpectedBytes
    )
    foreach ($root in $ModelSearchRoots) {
        if (-not (Test-Path $root)) { continue }
        foreach ($rel in $CandidateRelPaths) {
            $p = Join-Path $root $rel
            if (Test-Path $p) {
                $len = (Get-Item $p).Length
                if ($ExpectedBytes -le 0 -or $len -eq $ExpectedBytes) {
                    return $p
                }
            }
        }
    }
    return $null
}

function Copy-FileIfNeeded {
    param(
        [string]$Source,
        [string]$Dest,
        [string]$Label
    )
    $srcItem = Get-Item $Source
    if (Test-Path $Dest) {
        $dstItem = Get-Item $Dest
        if ($dstItem.Length -eq $srcItem.Length) {
            Write-Host ("    [已存在且字节一致，跳过复制] {0} ({1:N2} GB)" -f $Label, ($srcItem.Length / 1GB)) -ForegroundColor DarkGray
            return
        }
    }
    $destDir = Split-Path -Parent $Dest
    if (-not (Test-Path $destDir)) {
        New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    }
    $gb = [math]::Round($srcItem.Length / 1GB, 2)
    Write-Host ("    [复制中] {0} ({1} GB) ..." -f $Label, $gb) -ForegroundColor Cyan
    # 对大文件使用原生 FileStream 8MB 缓冲流拷贝，速度比 Copy-Item 更稳更快
    $inStream = [System.IO.File]::OpenRead($Source)
    try {
        $outStream = [System.IO.File]::Create($Dest)
        try {
            $buffer = New-Object byte[] (8 * 1024 * 1024)
            while (($read = $inStream.Read($buffer, 0, $buffer.Length)) -gt 0) {
                $outStream.Write($buffer, 0, $read)
            }
        } finally {
            $outStream.Dispose()
        }
    } finally {
        $inStream.Dispose()
    }
    $verifyLen = (Get-Item $Dest).Length
    if ($verifyLen -ne $srcItem.Length) {
        throw "复制校验失败: $Dest (预期 $($srcItem.Length) 字节，实际 $verifyLen 字节)"
    }
}

# 方案 A：INT8 精选常见视频生成模型清单（与 src-tauri/src/models/catalog.rs 严格对齐）
$PlanAModels = @(
    @{
        Label = "MiniMax-H3 Ref2VA 视频主模型 (INT8)"
        DestRel = "diffusion_models\minimax_h3_ref2va_pruned_int8_convrot.safetensors"
        Candidates = @("diffusion_models\minimax_h3_ref2va_pruned_int8_convrot.safetensors")
        Bytes = 20970379616
    },
    @{
        Label = "Qwen3-VL 32B 文本编码器 (INT8)"
        DestRel = "text_encoders\qwen3vl_32b_minimax_h3_int8_convrot.safetensors"
        Candidates = @("text_encoders\qwen3vl_32b_minimax_h3_int8_convrot.safetensors")
        Bytes = 27141342152
    },
    @{
        Label = "MiniMax-H3 Video VAE 视频解码器 (INT8)"
        DestRel = "vae\minimax_h3_video_vae_int8_convrot.safetensors"
        Candidates = @("vae\minimax_h3_video_vae_int8_convrot.safetensors")
        Bytes = 2811065184
    },
    @{
        Label = "MiniMax-H3 Audio VAE 原生音轨解码器 (FP32)"
        DestRel = "vae\minimax_h3_audio_vae_fp32.safetensors"
        Candidates = @("vae\minimax_h3_audio_vae_fp32.safetensors")
        Bytes = 605254808
    },
    @{
        Label = "TAEH3 实时预览解码器 (INT8)"
        DestRel = "vae_approx\taeh3_decoder_int8.safetensors"
        Candidates = @("vae_approx\taeh3_decoder_int8.safetensors")
        Bytes = 9902232
    },
    @{
        Label = "Pika Flex Ref2VA 6 步极速加速 LoRA (BF16)"
        DestRel = "loras\pika_h3_flex_ref2va_v1_bf16.safetensors"
        Candidates = @("loras\pika_h3_flex_ref2va_v1_bf16.safetensors")
        Bytes = 1956172304
    },
    @{
        Label = "LightX2V FL2V 8 步加速 LoRA (BF16)"
        DestRel = "loras\minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors"
        Candidates = @(
            "loras\minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors",
            "loras\minimax_h3_fl2v_turbo_8step_v1.0_768p_comfyui_bf16.safetensors"
        )
        Bytes = 1956193000
    },
    @{
        Label = "RelayVSR x2 极速超清主模型 (INT8)"
        DestRel = "upscale_models\relayvsr_x2_lightx2v_int8_convrot.safetensors"
        Candidates = @(
            "upscale_models\relayvsr_x2_lightx2v_int8_convrot.safetensors",
            "diffusion_models\relayvsr_x2_lightx2v_int8_convrot.safetensors"
        )
        Bytes = 5163295248
    },
    @{
        Label = "RelayVSR x2 Flash VAE (FP32)"
        DestRel = "vae\relayvsr_flash_vae_x2_fp32.safetensors"
        Candidates = @("vae\relayvsr_flash_vae_x2_fp32.safetensors")
        Bytes = 127759464
    },
    @{
        Label = "Ostris 2D 静帧图像解码器 (FP16)"
        DestRel = "vae\ostris_h3_image_vae_fp16.safetensors"
        Candidates = @("vae\ostris_h3_image_vae_fp16.safetensors")
        Bytes = 1168505512
    }
)

function Build-PortableDirectory {
    param(
        [string]$TargetDir,
        [bool]$IncludeVideoModels
    )

    $modeLabel = if ($IncludeVideoModels) { "方案 A 含模型完整版 (Full)" } else { "极简无模型版 (Lite)" }
    Write-Host "`n==> [组装] $modeLabel -> $TargetDir" -ForegroundColor Yellow

    # 1. 创建完整目录骨架
    $dirs = @(
        $TargetDir,
        (Join-Path $TargetDir "runtime\tela\bin"),
        (Join-Path $TargetDir "runtime\tela\assets"),
        (Join-Path $TargetDir "runtime\tela\presets"),
        (Join-Path $TargetDir "runtime\ffmpeg"),
        (Join-Path $TargetDir "models\diffusion_models"),
        (Join-Path $TargetDir "models\text_encoders"),
        (Join-Path $TargetDir "models\vae"),
        (Join-Path $TargetDir "models\vae_approx"),
        (Join-Path $TargetDir "models\upscale_models"),
        (Join-Path $TargetDir "models\latent_upscale_models"),
        (Join-Path $TargetDir "models\loras"),
        (Join-Path $TargetDir "models\model_patches"),
        (Join-Path $TargetDir "models\refmods"),
        (Join-Path $TargetDir "models\plato_keys"),
        (Join-Path $TargetDir "models\dials"),
        (Join-Path $TargetDir "projects"),
        (Join-Path $TargetDir "outputs"),
        (Join-Path $TargetDir "data\cache"),
        (Join-Path $TargetDir "data\spill"),
        (Join-Path $TargetDir "data\live_preview"),
        (Join-Path $TargetDir "data\logs")
    )
    foreach ($d in $dirs) {
        New-Item -ItemType Directory -Force -Path $d | Out-Null
    }

    # 2. 清理本机调试残留（确保交付给用户的目录处于全新初始态）
    if ($CleanRuntimeData) {
        $dataDir = Join-Path $TargetDir "data"
        Get-ChildItem -Path $dataDir -Force -ErrorAction SilentlyContinue | ForEach-Object {
            if ($_.PSIsContainer) {
                Get-ChildItem -Path $_.FullName -Force -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
            } else {
                Remove-Item -Path $_.FullName -Force -ErrorAction SilentlyContinue
            }
        }
        foreach ($emptyRoot in @("projects", "outputs")) {
            Get-ChildItem -Path (Join-Path $TargetDir $emptyRoot) -Force -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        }
        # 极简版顺手确保 models 下不存在残留大模型（仅保留接下来写入的 9.4MB 实时预览小权重）
        if (-not $IncludeVideoModels) {
            Get-ChildItem -Path (Join-Path $TargetDir "models") -Recurse -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
        }
    }

    # 3. 复制最新主程序与便携标记
    Copy-Item -Path $ExeSrc -Destination (Join-Path $TargetDir "TelaStudio.exe") -Force
    Set-Content -Path (Join-Path $TargetDir "portable.flag") -Value "portable=true" -Encoding ASCII

    # 4. 复制 TELA 最小化运行时（自动跳过 140MB 未使用的 tela.dll / include / lib）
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
            Copy-Item -Path $src -Destination (Join-Path $TargetDir "runtime\tela\bin\$f") -Force
        }
    }

    foreach ($sub in @("assets", "presets")) {
        $dstSub = Join-Path $TargetDir "runtime\tela\$sub"
        if (Test-Path $dstSub) { Remove-Item -Path $dstSub -Recurse -Force }
        Copy-Item -Path (Join-Path $TelaRuntimeSrc $sub) -Destination $dstSub -Recurse -Force
    }

    foreach ($lic in @("LICENSE", "LICENSE.LGPL-2.1", "THIRD_PARTY_NOTICES.txt")) {
        $src = Join-Path $TelaRuntimeSrc $lic
        if (Test-Path $src) {
            Copy-Item -Path $src -Destination (Join-Path $TargetDir "runtime\tela\$lic") -Force
        }
    }

    # 5. 复制便携 FFmpeg / FFprobe
    foreach ($ff in @("ffmpeg.exe", "ffprobe.exe")) {
        $src = Join-Path $FfmpegBinDir $ff
        if (Test-Path $src) {
            Copy-Item -Path $src -Destination (Join-Path $TargetDir "runtime\ffmpeg\$ff") -Force
        } else {
            Write-Warning "未找到 $src，导出成片功能需手动补入 runtime\ffmpeg\$ff"
        }
    }

    # 6. 复制模型文件
    if ($IncludeVideoModels) {
        foreach ($m in $PlanAModels) {
            $src = Find-ModelSource -CandidateRelPaths $m.Candidates -ExpectedBytes $m.Bytes
            if (-not $src) {
                throw "未找到模型文件 [$($m.Label)]，已搜索目录: $($ModelSearchRoots -join '; ')"
            }
            $dst = Join-Path $TargetDir ("models\" + $m.DestRel)
            Copy-FileIfNeeded -Source $src -Dest $dst -Label $m.Label
        }
    } else {
        # 极简版仅内置 9.4MB 实时预览小权重，其余大模型由用户打开软件后按需下载或关联 ComfyUI 目录
        $previewSpec = $PlanAModels | Where-Object { $_.DestRel -like "*taeh3*" } | Select-Object -First 1
        $previewSrc = Find-ModelSource -CandidateRelPaths $previewSpec.Candidates -ExpectedBytes $previewSpec.Bytes
        if ($previewSrc) {
            Copy-FileIfNeeded -Source $previewSrc -Dest (Join-Path $TargetDir ("models\" + $previewSpec.DestRel)) -Label $previewSpec.Label
        }
    }

    # 7. 写入对应版本的中文使用说明
    if ($IncludeVideoModels) {
        $readme = @"
============================================================
  TELA Studio 绿色便携整合包（视频模型精选完整版 · 解压即用）
============================================================

一、快速开始（无需下载大模型，双击直接生视频）
1. 请将本文件夹解压到非 C 盘目录（建议全英文路径，例如 D:\TelaStudio）。
2. 双击根目录下的「TelaStudio.exe」即可启动，无需命令行、无需安装 Python。
3. 本整合包已内置全套常见视频生成模型，进入「快捷创作」或「AI 导演台」即可直接出片：
   - 支持文生视频、图生视频、多图/视频/音色全能参考（Ref2VA）与原生立体声音轨
   - 内置 6 步 / 8 步极速加速 LoRA，秒级预览构图与节奏
   - 内置 RelayVSR x2 极速超清放大与 Ostris 静帧出图解码器
   - 如需更多扩展模型（首尾帧 FL2VA、Ideogram 4.6 修图、4x/SeedVR2 超清、ControlNet、Viggle 换脸等），可在软件内「模型中心」按需一键下载。

二、已内置模型清单（共约 58 GB）
- diffusion_models\minimax_h3_ref2va_pruned_int8_convrot.safetensors   （全能参考/文生/图生视频主模型 INT8）
- text_encoders\qwen3vl_32b_minimax_h3_int8_convrot.safetensors        （Qwen3-VL 32B 文本理解编码器 INT8）
- vae\minimax_h3_video_vae_int8_convrot.safetensors                    （MiniMax-H3 视频解码器 INT8）
- vae\minimax_h3_audio_vae_fp32.safetensors                            （MiniMax-H3 原生音频解码器 FP32）
- vae_approx\taeh3_decoder_int8.safetensors                            （实时预览小解码器 INT8）
- loras\pika_h3_flex_ref2va_v1_bf16.safetensors                        （Pika 6 步极速加速 LoRA）
- loras\minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors      （LightX2V 8 步加速 LoRA）
- upscale_models\relayvsr_x2_lightx2v_int8_convrot.safetensors         （RelayVSR x2 超清放大主模型 INT8）
- vae\relayvsr_flash_vae_x2_fp32.safetensors                           （RelayVSR x2 配套 Flash VAE）
- vae\ostris_h3_image_vae_fp16.safetensors                             （Ostris 2D 静帧出图解码器 FP16）

三、硬件要求
- 显卡：NVIDIA RTX 30 / 40 / 50 系列（建议 16 GB / 24 GB 显存体验最佳；8–12 GB 显存可自动卸载运行，也可在模型中心下载 INT4 轻量版）
- 驱动：请确保 NVIDIA 显卡驱动已更新至支持 CUDA 13 的较新版本
- 系统：Windows 10 / 11 64 位（若极老系统提示缺 WebView2，安装微软官方 Edge WebView2 运行时即可）

四、目录说明（所有缓存与工程均保存在本目录内，不污染 C 盘）
- models\    内置模型权重目录（支持在设置中额外关联已有 ComfyUI 模型目录）
- projects\  导演分镜工程与素材文件
- outputs\   生成的素材与导出的完整成片 MP4
- data\      配置、缓存与运行日志
- runtime\   内置 TELA 推理引擎、FFmpeg 及开源许可声明（请勿删除）
"@
    } else {
        $readme = @"
============================================================
  TELA Studio 绿色便携版（极简程序包 · 按需下载模型）
============================================================

一、快速开始
1. 请将本文件夹解压到非 C 盘目录（建议全英文路径，例如 D:\TelaStudio）。
2. 双击根目录下的「TelaStudio.exe」即可启动，无需命令行、无需安装 Python。
3. 本版本为极简轻装包（不含大模型权重），首次启动会自动检测显卡显存并推荐最适合的模型档位：
   - 如果你电脑中已有 ComfyUI 模型目录，可直接点击「关联已有模型目录」零复制复用；
   - 否则打开「模型中心」，勾选推荐视频核心包（支持国内魔搭高速源、断点续传与 SHA256 校验）一键下载即可开用。

二、硬件要求
- 显卡：NVIDIA RTX 30 / 40 / 50 系列（显存 6 GB 及以上，8–16 GB 推荐 INT4，24 GB 畅享 INT8 满血版）
- 驱动：请确保 NVIDIA 显卡驱动已更新至支持 CUDA 13 的较新版本
- 系统：Windows 10 / 11 64 位（若极老系统提示缺 WebView2，安装微软官方 Edge WebView2 运行时即可）

三、目录说明（所有缓存与工程均保存在本目录内，不污染 C 盘）
- models\    模型权重主目录（仅预置 10 MB 实时预览解码器）
- projects\  导演分镜工程与素材文件
- outputs\   生成的素材与导出的完整成片 MP4
- data\      配置、缓存与运行日志
- runtime\   内置 TELA 推理引擎、FFmpeg 及开源许可声明（请勿删除）
"@
    }
    [IO.File]::WriteAllText((Join-Path $TargetDir "使用说明.txt"), $readme, [Text.UTF8Encoding]::new($true))

    $exeSizeMb = [math]::Round((Get-Item (Join-Path $TargetDir "TelaStudio.exe")).Length / 1MB, 2)
    $totalBytes = (Get-ChildItem -Path $TargetDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
    $totalGb = [math]::Round($totalBytes / 1GB, 2)
    $totalMb = [math]::Round($totalBytes / 1MB, 1)

    Write-Host "==> 组装完成: $TargetDir" -ForegroundColor Green
    Write-Host "    主程序大小: $exeSizeMb MB"
    Write-Host "    总大小: $totalGb GB ($totalMb MB)"

    if ($Archive) {
        $sevenZip = Get-Command 7zr, 7z -ErrorAction SilentlyContinue | Select-Object -First 1
        $sevenZipExe = if ($sevenZip) { $sevenZip.Source } elseif (Test-Path "L:\pack\tools\7zr.exe") { "L:\pack\tools\7zr.exe" } else { $null }
        if (-not $sevenZipExe) {
            Write-Warning "未找到 7zr/7z 命令，跳过压缩步骤"
        } else {
            $archivePath = "$TargetDir.7z"
            Get-ChildItem -Path (Split-Path -Parent $archivePath) -Filter ((Split-Path -Leaf $archivePath) + "*") -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
            # 含大模型权重基本不可压缩，使用 -mx=1 极速打包；极简版使用 -mx=5 平衡体积
            $mx = if ($IncludeVideoModels) { "-mx=1" } else { "-mx=5" }
            $args = @("a", "-t7z", $mx)
            if ($ArchiveVolumeGB -gt 0 -and $IncludeVideoModels) {
                $args += "-v${ArchiveVolumeGB}g"
            }
            $args += @($archivePath, $TargetDir)
            Write-Host "==> 正在使用 $sevenZipExe 压缩 ($mx) -> $archivePath ..." -ForegroundColor Yellow
            & $sevenZipExe @args
            if ($LASTEXITCODE -ne 0) { throw "7z 压缩失败: $archivePath" }
            Write-Host "==> 压缩完成: $archivePath" -ForegroundColor Green
        }
    }
}

if ($Edition -eq "Lite" -or $Edition -eq "Both") {
    Build-PortableDirectory -TargetDir $LiteOutDir -IncludeVideoModels:$false
}
if ($Edition -eq "Full" -or $Edition -eq "Both") {
    Build-PortableDirectory -TargetDir $FullOutDir -IncludeVideoModels:$true
}
