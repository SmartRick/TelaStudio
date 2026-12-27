//! 硬件与环境自检：调用 `tela doctor --json` 解析显卡架构、驱动、显存、内存与模型资产，
//! 自动为普通用户推荐最佳显存档位与量化方案。

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::{AppError, AppResult};
use crate::paths::{AppConfig, AppPaths};

/// 进程级硬件体检缓存：页面刷新时复用已探测的显卡/驱动/内存基线，仅实时重扫模型清单（~2ms）
static CACHED_DOCTOR_BASE: OnceLock<Mutex<Option<DoctorReport>>> = OnceLock::new();

fn doctor_cache_slot() -> &'static Mutex<Option<DoctorReport>> {
    CACHED_DOCTOR_BASE.get_or_init(|| Mutex::new(None))
}

/// 供启动引导（页面刷新）使用的快速体检：命中缓存时免重复拉起 `tela doctor` 子进程，但始终实时重扫本地模型目录
pub async fn run_doctor_cached(paths: &AppPaths, cfg: &AppConfig) -> AppResult<DoctorReport> {
    let tela_bin = paths.effective_tela_bin(cfg);
    if tela_bin.exists() {
        let cached = doctor_cache_slot()
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if let Some(mut rep) = cached {
            if rep.has_tela_bin && rep.gpu_supported {
                let inventory = scan_model_inventory(paths, cfg);
                let has_ffmpeg = paths.ffmpeg_bin.exists() && paths.ffprobe_bin.exists();
                rep.has_ffmpeg = has_ffmpeg;
                rep.ok = rep.gpu_supported && inventory.video_ready && has_ffmpeg;
                rep.inventory = inventory;
                return Ok(rep);
            }
        }
    }
    run_doctor(paths, cfg).await
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareRecommendation {
    pub tier_id: String,
    pub tier_label: String,
    pub vram_budget: String,
    pub quant_profile: String,
    pub recommended_pack_id: String,
    pub summary: String,
    pub warnings: Vec<String>,
    pub supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInventory {
    pub diffusion_models: Vec<String>,
    pub text_encoders: Vec<String>,
    pub vaes: Vec<String>,
    pub loras: Vec<String>,
    pub upscalers: Vec<String>,
    #[serde(default)]
    pub model_patches: Vec<String>,
    pub refmods: Vec<String>,
    pub has_ref2va: bool,
    pub has_fl2va: bool,
    pub has_h3_image: bool,
    pub has_ideogram: bool,
    #[serde(default)]
    pub has_viggle_remake: bool,
    #[serde(default)]
    pub has_viggle_remake_swap: bool,
    #[serde(default)]
    pub has_viggle_remake_edit: bool,
    #[serde(default)]
    pub has_fasth3: bool,
    #[serde(default)]
    pub has_controlnet: bool,
    #[serde(default)]
    pub has_pih3: bool,
    #[serde(default)]
    pub has_pih3_4step: bool,
    #[serde(default)]
    pub has_pih3_2step: bool,
    #[serde(default)]
    pub has_anyflow2: bool,
    #[serde(default)]
    pub has_codecopsd: bool,
    #[serde(default)]
    pub has_latent_upscaler_3d: bool,
    #[serde(default)]
    pub has_taomate_refvsr: bool,
    #[serde(default)]
    pub has_video_vae_fp16: bool,
    pub has_text_encoder: bool,
    pub has_video_vae: bool,
    pub has_audio_vae: bool,
    pub has_image_vae: bool,
    pub has_preview_tae: bool,
    pub has_relayvsr: bool,
    #[serde(default)]
    pub has_relayvsr_x4: bool,
    pub has_seedvr2: bool,
    #[serde(default)]
    pub has_seedvr2_3b: bool,
    #[serde(default)]
    pub has_seedvr2_7b: bool,
    pub default_ref2va: Option<String>,
    pub default_fl2va: Option<String>,
    #[serde(default)]
    pub default_fasth3: Option<String>,
    #[serde(default)]
    pub default_viggle_swap: Option<String>,
    #[serde(default)]
    pub default_viggle_edit: Option<String>,
    #[serde(default)]
    pub default_controlnet: Option<String>,
    #[serde(default)]
    pub default_h3_image: Option<String>,
    #[serde(default)]
    pub default_ideogram: Option<String>,
    pub default_ref2va_turbo: Option<String>,
    pub default_fl2va_turbo: Option<String>,
    #[serde(default)]
    pub default_anyflow2_ref2va: Option<String>,
    #[serde(default)]
    pub default_anyflow2_t2va: Option<String>,
    #[serde(default)]
    pub default_pih3_4step: Option<String>,
    #[serde(default)]
    pub default_pih3_2step: Option<String>,
    #[serde(default)]
    pub default_codecopsd: Option<String>,
    #[serde(default)]
    pub default_latent_upscaler_3d: Option<String>,
    #[serde(default)]
    pub default_taomate_adapter: Option<String>,
    #[serde(default)]
    pub default_taomate_upsampler: Option<String>,
    pub video_ready: bool,
    pub missing_for_video: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub tela_version: String,
    pub ok: bool,
    pub has_tela_bin: bool,
    pub has_ffmpeg: bool,
    pub gpu_name: String,
    pub gpu_cc: u32,
    pub gpu_supported: bool,
    pub gpu_support_label: String,
    pub driver_version: u32,
    pub runtime_version: u32,
    pub kernel_image_ok: bool,
    pub kernel_image_error: String,
    pub vram_total_mb: u64,
    pub vram_free_mb: u64,
    pub ram_total_mb: u64,
    pub ram_avail_mb: u64,
    pub recommendation: HardwareRecommendation,
    pub inventory: ModelInventory,
}

pub async fn run_doctor(paths: &AppPaths, cfg: &AppConfig) -> AppResult<DoctorReport> {
    let tela_bin = paths.effective_tela_bin(cfg);
    let inventory = scan_model_inventory(paths, cfg);
    let has_ffmpeg = paths.ffmpeg_bin.exists() && paths.ffprobe_bin.exists();

    if !tela_bin.exists() {
        return Ok(DoctorReport {
            tela_version: "未安装".to_string(),
            ok: false,
            has_tela_bin: false,
            has_ffmpeg,
            gpu_name: "未检测".to_string(),
            gpu_cc: 0,
            gpu_supported: false,
            gpu_support_label: "missing_runtime".to_string(),
            driver_version: 0,
            runtime_version: 0,
            kernel_image_ok: false,
            kernel_image_error: format!("未找到引擎文件: {}", tela_bin.display()),
            vram_total_mb: 0,
            vram_free_mb: 0,
            ram_total_mb: 0,
            ram_avail_mb: 0,
            recommendation: HardwareRecommendation {
                tier_id: "unknown".to_string(),
                tier_label: "等待引擎就绪".to_string(),
                vram_budget: "auto".to_string(),
                quant_profile: "w4a8".to_string(),
                recommended_pack_id: "video_core_int4".to_string(),
                summary: format!("请检查引擎可执行文件是否完整：{}", tela_bin.display()),
                warnings: vec!["缺少 TELA 推理引擎二进制文件".to_string()],
                supported: false,
            },
            inventory,
        });
    }

    let mut cmd = Command::new(&tela_bin);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.stdin(Stdio::null());
    cmd.args(["doctor", "--json"]);
    for (k, v) in paths.build_tela_env(cfg, None) {
        cmd.env(k, v);
    }

    let out = cmd
        .output()
        .await
        .map_err(|e| AppError::msg(format!("执行引擎体检失败: {e}")))?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let val: serde_json::Value = serde_json::from_str(stdout.trim()).map_err(|e| {
        AppError::msg(format!(
            "解析体检结果失败: {e} ({})",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    })?;

    let tela_version = val
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let gpu = val.get("gpu");
    let host = val.get("host");

    let gpu_name = gpu
        .and_then(|g| g.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("未检测到 NVIDIA 显卡")
        .to_string();
    let gpu_cc = gpu
        .and_then(|g| g.get("cc"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let gpu_ok = gpu
        .and_then(|g| g.get("ok"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let gpu_support_label = gpu
        .and_then(|g| g.get("support"))
        .and_then(|v| v.as_str())
        .unwrap_or("unsupported")
        .to_string();
    let driver_version = gpu
        .and_then(|g| g.get("driver_version"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let runtime_version = gpu
        .and_then(|g| g.get("runtime_version"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let kernel_image_ok = gpu
        .and_then(|g| g.get("kernel_image_ok"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let kernel_image_error = gpu
        .and_then(|g| g.get("kernel_image_error"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let vram_total_mb = gpu
        .and_then(|g| g.get("vram_total_mb"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let vram_free_mb = gpu
        .and_then(|g| g.get("vram_free_mb"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let ram_total_mb = host
        .and_then(|h| h.get("ram_total_mb"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let ram_avail_mb = host
        .and_then(|h| h.get("ram_avail_mb"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let recommendation = compute_recommendation(
        &gpu_name,
        gpu_cc,
        gpu_ok,
        kernel_image_ok,
        &kernel_image_error,
        driver_version,
        runtime_version,
        vram_total_mb,
        ram_total_mb,
        has_ffmpeg,
    );

    let report = DoctorReport {
        tela_version,
        ok: gpu_ok && kernel_image_ok && inventory.video_ready && has_ffmpeg,
        has_tela_bin: true,
        has_ffmpeg,
        gpu_name,
        gpu_cc,
        gpu_supported: gpu_ok && kernel_image_ok,
        gpu_support_label,
        driver_version,
        runtime_version,
        kernel_image_ok,
        kernel_image_error,
        vram_total_mb,
        vram_free_mb,
        ram_total_mb,
        ram_avail_mb,
        recommendation,
        inventory,
    };
    if let Ok(mut slot) = doctor_cache_slot().lock() {
        *slot = Some(report.clone());
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn compute_recommendation(
    gpu_name: &str,
    cc: u32,
    gpu_ok: bool,
    kernel_ok: bool,
    kernel_err: &str,
    driver_ver: u32,
    runtime_ver: u32,
    vram_mb: u64,
    ram_mb: u64,
    has_ffmpeg: bool,
) -> HardwareRecommendation {
    let mut warnings = Vec::new();
    let mut supported = gpu_ok && kernel_ok;

    if !gpu_ok {
        warnings.push("未检测到可用的 NVIDIA CUDA 显卡，请确认已安装最新 NVIDIA 显卡驱动。".to_string());
    }
    let same_cuda_major = driver_ver / 1000 == runtime_ver / 1000;
    if driver_ver > 0
        && runtime_ver > 0
        && driver_ver < runtime_ver
        && (!(gpu_ok && kernel_ok) || !same_cuda_major)
    {
        #[cfg(windows)]
        warnings.push("当前显卡驱动版本偏低，请更新至最新 NVIDIA Game Ready / Studio 驱动。".to_string());
        #[cfg(not(windows))]
        warnings.push("当前显卡驱动版本偏低，请升级宿主机 NVIDIA 驱动或切换更高版本 GPU 镜像。".to_string());
    }
    if gpu_ok && !kernel_ok {
        supported = false;
        let hint = if cc > 0 && cc < 86 {
            format!("当前显卡（{gpu_name}）架构较旧，整合包默认适配 RTX 30/40/50 系列显卡。")
        } else if !kernel_err.is_empty() {
            format!("显卡内核兼容性检测未通过：{kernel_err}")
        } else {
            "当前显卡暂不支持此版本引擎。".to_string()
        };
        warnings.push(hint);
    }
    if ram_mb > 0 && ram_mb < 15_000 {
        warnings.push("系统内存低于 16 GB，生成高画质视频时将自动启用硬盘缓存保护。".to_string());
    }
    if !has_ffmpeg {
        warnings.push("未找到 FFmpeg 媒体工具，合片导出与抽帧功能将不可用。".to_string());
    }

    let vram_gb = vram_mb as f64 / 1024.0;
    let is_blackwell = cc >= 120;

    let (tier_id, tier_label, vram_budget, quant_profile, recommended_pack_id, summary) =
        if vram_gb >= 22.0 {
            (
                "24gb_plus",
                "24 GB 畅享模式",
                "auto",
                if is_blackwell { "nvfp4" } else { "int8" },
                "video_core_int8",
                "显卡显存充裕，推荐 INT8 高画质方案，可全程显存常驻极速出片。",
            )
        } else if vram_gb >= 15.0 {
            (
                "16gb",
                "16 GB 流畅模式",
                "14gb",
                "w4a8",
                "video_core_int4",
                "推荐 INT4 轻量高清方案，720p 视频与 2x 超分均可流畅运行。",
            )
        } else if vram_gb >= 11.0 {
            (
                "12gb",
                "12 GB 均衡模式",
                "10gb",
                "w4a8",
                "video_core_int4",
                "推荐 INT4 均衡方案，自动开启显存流式调度，稳定出片不爆显存。",
            )
        } else if vram_gb >= 7.2 {
            (
                "8gb",
                "8 GB 省显存模式",
                "6gb",
                "w4a8",
                "video_core_int4",
                "推荐 INT4 + 省显存流式模式，建议搭配 2x 超分输出高清视频。",
            )
        } else {
            (
                "6gb_low",
                "低显存兼容模式",
                "4gb",
                "w4a8",
                "video_core_int4",
                "自动启用极限低显存流式加载（最低支持 3–4 GB 显存），单镜耗时会略长。",
            )
        };

    HardwareRecommendation {
        tier_id: tier_id.to_string(),
        tier_label: tier_label.to_string(),
        vram_budget: vram_budget.to_string(),
        quant_profile: quant_profile.to_string(),
        recommended_pack_id: recommended_pack_id.to_string(),
        summary: summary.to_string(),
        warnings,
        supported,
    }
}

pub fn scan_model_inventory(paths: &AppPaths, cfg: &AppConfig) -> ModelInventory {
    let mut roots = vec![paths.models_dir.clone()];
    if let Some(cm) = cfg
        .comfyui_models_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = Path::new(cm).to_path_buf();
        if p.exists() && !roots.contains(&p) {
            roots.push(p);
        }
    }

    let diffusion_models = collect_safetensors(&roots, &["diffusion_models", "unet"]);
    let text_encoders = collect_safetensors(&roots, &["text_encoders", "clip"]);
    let vaes = collect_safetensors(&roots, &["vae", "vae_approx"]);
    let loras = collect_safetensors(&roots, &["loras"]);
    let upscalers = collect_safetensors(&roots, &["upscale_models", "latent_upscale_models"]);
    let model_patches = collect_safetensors(&roots, &["model_patches"]);
    let refmods = collect_safetensors(&roots, &["refmods"]);

    // TELA 搜索超分器时会同时查找 diffusion_models/ 与 upscale_models/
    let upscale_candidates = collect_safetensors(&roots, &["upscale_models", "diffusion_models"]);

    let default_ref2va = pick_best(
        &diffusion_models,
        &["ref2va", "minimax_h3_ref2va", "minimax-h3-ref2va"],
    );
    let default_fl2va = pick_best(
        &diffusion_models,
        &["fl2va", "minimax_h3_fl2va", "minimax-h3-fl2va"],
    );
    let default_fasth3 = pick_best(&diffusion_models, &["fasth3_omniref", "fasth3"]);
    let default_viggle_swap = pick_best(&diffusion_models, &["viggle_remake_swap", "viggle-remake-swap"]);
    let default_viggle_edit = pick_best(&diffusion_models, &["viggle_remake_edit", "viggle-remake-edit"]);
    let default_h3_image = pick_best(
        &diffusion_models,
        &["minimax_h3_image", "minimax-h3-image", "h3-image"],
    );
    let default_ideogram = pick_best(&diffusion_models, &["ideogram_4.6", "ideogram-4.6"]);
    let default_controlnet = pick_best(&model_patches, &["controlnet"]);

    let has_h3_image = default_h3_image.is_some();
    let has_ideogram = default_ideogram.is_some();
    let has_viggle_remake_swap = default_viggle_swap.is_some();
    let has_viggle_remake_edit = default_viggle_edit.is_some();
    let has_viggle_remake = has_viggle_remake_swap
        || has_viggle_remake_edit
        || diffusion_models
            .iter()
            .any(|m| m.to_lowercase().contains("viggle_remake") || m.to_lowercase().contains("viggle-remake"));
    let has_fasth3 = default_fasth3.is_some();
    let has_controlnet = default_controlnet.is_some();

    let all_adapters: Vec<String> = loras
        .iter()
        .chain(diffusion_models.iter())
        .cloned()
        .collect();
    let default_pih3_4step = pick_best(&all_adapters, &["pi_h3_1_5_4step", "pi_h3_4step"]);
    let default_pih3_2step = pick_best(&all_adapters, &["pi_h3_1_5_2step", "pi_h3_2step"]);
    let has_pih3_4step = default_pih3_4step.is_some();
    let has_pih3_2step = default_pih3_2step.is_some();
    let has_pih3 = has_pih3_4step
        || has_pih3_2step
        || all_adapters.iter().any(|m| m.to_lowercase().contains("pi_h3"));

    let default_anyflow2_ref2va = pick_best(&loras, &["anyflow2_h3_ref2va", "anyflow2-h3-ref2va"]);
    let default_anyflow2_t2va = pick_best(&loras, &["anyflow2_h3_t2va", "anyflow2-h3-t2va"]);
    let has_anyflow2 = default_anyflow2_ref2va.is_some() || default_anyflow2_t2va.is_some();

    let default_codecopsd = pick_best(&loras, &["codecopsd_minimax_h3", "codecopsd"]);
    let has_codecopsd = default_codecopsd.is_some();

    let default_latent_upscaler_3d = pick_best(&upscalers, &["minimax_h3_latent_upscaler_3d", "latent_upscaler_3d"]);
    let has_latent_upscaler_3d = default_latent_upscaler_3d.is_some();
    let default_taomate_adapter = pick_best(&loras, &["taomate_refvsr_adapter", "taomate_refvsr"]);
    let default_taomate_upsampler =
        pick_best(&upscalers, &["taomate_refvsr_upsampler", "taomate_refvsr"]);
    let has_taomate_refvsr = default_taomate_adapter.is_some()
        && default_taomate_upsampler.is_some()
        && (default_ref2va.is_some() || default_fl2va.is_some());

    let has_text_encoder = text_encoders
        .iter()
        .any(|m| m.to_lowercase().contains("qwen3vl"));
    let has_video_vae = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("minimax_h3_video_vae") && m.to_lowercase().contains("int8"));
    let has_video_vae_fp16 = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("minimax_h3_video_vae") && m.to_lowercase().contains("fp16"));
    let has_video_vae_any = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("minimax_h3_video_vae"));
    let has_audio_vae = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("minimax_h3_audio_vae"));
    let has_image_vae = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("ostris_h3_image_vae"));
    let has_preview_tae = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("taeh3"));

    // RelayVSR x2 / x4 分别需要对应的主权重与配套 Flash VAE，与 TELA C++ resolve_alias/resolve_vae_path 完全对齐
    let has_relayvsr_x2_dit = upscale_candidates.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("relayvsr") && !low.contains("vae") && !low.contains("flash") && !low.contains("x4")
    });
    let has_relayvsr_x2_vae = vaes.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("relayvsr") && (low.contains("flash") || low.contains("vae")) && !low.contains("x4")
    });
    let has_relayvsr = has_relayvsr_x2_dit && has_relayvsr_x2_vae;

    let has_relayvsr_x4_dit = upscale_candidates.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("relayvsr") && low.contains("x4") && !low.contains("vae") && !low.contains("flash")
    });
    let has_relayvsr_x4_vae = vaes.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("relayvsr") && low.contains("x4") && (low.contains("flash") || low.contains("vae"))
    });
    let has_relayvsr_x4 = has_relayvsr_x4_dit && has_relayvsr_x4_vae;

    // SeedVR2 需要 TELA 兼容格式（INT8/FP16/BF16，排除 TELA 拒收的 FP8）+ 配套 EMA VAE
    let has_seedvr2_vae = vaes.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("seedvr2_ema_vae") || (low.contains("seedvr2") && low.contains("vae")) || low.starts_with("ema_vae")
    });
    let has_seedvr2_3b_dit = upscale_candidates.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("seedvr2") && !low.contains("vae") && !low.contains("fp8") && low.contains("3b")
    });
    let has_seedvr2_7b_dit = upscale_candidates.iter().any(|m| {
        let low = m.to_ascii_lowercase();
        low.contains("seedvr2") && !low.contains("vae") && !low.contains("fp8") && low.contains("7b")
    });
    let has_seedvr2_3b = has_seedvr2_3b_dit && has_seedvr2_vae;
    let has_seedvr2_7b = has_seedvr2_7b_dit && has_seedvr2_vae;
    let has_seedvr2 = has_seedvr2_3b || has_seedvr2_7b;

    let default_ref2va_turbo = pick_best(
        &loras,
        &["pika_h3_flex_ref2va", "anyflow2_h3_ref2va"],
    );
    let default_fl2va_turbo = pick_best(
        &loras,
        &["minimax_h3_fl2v_turbo", "anyflow2_h3_t2va"],
    );

    let mut missing = Vec::new();
    if default_ref2va.is_none() && default_fl2va.is_none() {
        missing.push("视频核心主模型（MiniMax-H3 Ref2VA 或 FL2VA）".to_string());
    }
    if !has_text_encoder {
        missing.push("文本理解编码器（Qwen3-VL）".to_string());
    }
    if !has_video_vae {
        if has_video_vae_any {
            missing.push("视频解码器 INT8（minimax_h3_video_vae_int8_convrot.safetensors）".to_string());
        } else {
            missing.push("视频解码器（MiniMax-H3 Video VAE）".to_string());
        }
    }
    if !has_audio_vae {
        missing.push("原生音频解码器（MiniMax-H3 Audio VAE）".to_string());
    }

    let video_ready = missing.is_empty();

    ModelInventory {
        diffusion_models,
        text_encoders,
        vaes,
        loras,
        upscalers,
        model_patches,
        refmods,
        has_ref2va: default_ref2va.is_some(),
        has_fl2va: default_fl2va.is_some(),
        has_h3_image,
        has_ideogram,
        has_viggle_remake,
        has_viggle_remake_swap,
        has_viggle_remake_edit,
        has_fasth3,
        has_controlnet,
        has_pih3,
        has_pih3_4step,
        has_pih3_2step,
        has_anyflow2,
        has_codecopsd,
        has_latent_upscaler_3d,
        has_taomate_refvsr,
        has_video_vae_fp16,
        has_text_encoder,
        has_video_vae: has_video_vae_any,
        has_audio_vae,
        has_image_vae,
        has_preview_tae,
        has_relayvsr,
        has_relayvsr_x4,
        has_seedvr2,
        has_seedvr2_3b,
        has_seedvr2_7b,
        default_ref2va,
        default_fl2va,
        default_fasth3,
        default_viggle_swap,
        default_viggle_edit,
        default_controlnet,
        default_h3_image,
        default_ideogram,
        default_ref2va_turbo,
        default_fl2va_turbo,
        default_anyflow2_ref2va,
        default_anyflow2_t2va,
        default_pih3_4step,
        default_pih3_2step,
        default_codecopsd,
        default_latent_upscaler_3d,
        default_taomate_adapter,
        default_taomate_upsampler,
        video_ready,
        missing_for_video: missing,
    }
}

fn collect_safetensors(roots: &[std::path::PathBuf], subdirs: &[&str]) -> Vec<String> {
    let mut set = HashSet::new();
    for root in roots {
        for sub in subdirs {
            let dir = root.join(sub);
            if !dir.is_dir() {
                continue;
            }
            walk_safetensors(&dir, 0, &mut set);
        }
    }
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort();
    out
}

fn walk_safetensors(dir: &Path, depth: usize, out: &mut HashSet<String>) {
    if depth > 2 {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                walk_safetensors(&p, depth + 1, out);
            } else if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                if name.to_ascii_lowercase().ends_with(".safetensors") {
                    out.insert(name.to_string());
                }
            }
        }
    }
}

fn pick_best(list: &[String], keywords: &[&str]) -> Option<String> {
    // 优先选 INT8 / INT4 / NVFP4 剪枝量化版
    for kw in keywords {
        if let Some(hit) = list.iter().find(|n| {
            let low = n.to_ascii_lowercase();
            low.contains(kw) && (low.contains("int8") || low.contains("int4") || low.contains("nvfp4"))
        }) {
            return Some(hit.clone());
        }
    }
    for kw in keywords {
        if let Some(hit) = list.iter().find(|n| n.to_ascii_lowercase().contains(kw)) {
            return Some(hit.clone());
        }
    }
    None
}

/// 校验指定超分引擎（relayvsr / seedvr2 / seedvr2-7b）及其配套 VAE 是否已就绪，
/// 避免未安装时提交给 `tela serve` 被误报 `missing required string field 'prompt'`。
pub fn validate_upscaler_ready(inv: &ModelInventory, upscaler: &str) -> AppResult<String> {
    let trimmed = upscaler.trim();
    let spec = if trimmed.is_empty() {
        "relayvsr"
    } else {
        trimmed
    };
    let base = spec
        .split(':')
        .next()
        .unwrap_or(spec)
        .trim()
        .to_ascii_lowercase();

    if base == "none" || base == "off" {
        return Err(AppError::msg("请选择一个可用的超清放大引擎"));
    }

    if base == "taomate_refvsr" || base == "taomate-refvsr" {
        if !inv.has_taomate_refvsr {
            return Err(AppError::msg(
                "未检测到完整的 TaoMate-RefVSR 引导超分模型（需同时安装 adapter LoRA、upsampler 权重与 H3 视频主模型），请前往「模型中心」补齐后再试。",
            ));
        }
        return Ok("taomate_refvsr".to_string());
    }

    if base.starts_with("relayvsr") {
        let is_x4 = base.contains("x4");
        if is_x4 {
            if !inv.has_relayvsr_x4 {
                return Err(AppError::msg(
                    "未检测到完整的 RelayVSR 4x 超清模型（需同时安装 x4 主权重与 x4 Flash VAE），请前往「模型中心」下载「RelayVSR 4x 极速超清增强包」后再试。",
                ));
            }
            return Ok(spec.to_string());
        }
        if !inv.has_relayvsr {
            return Err(AppError::msg(
                "未检测到完整的 RelayVSR 2x 超清模型（需同时安装主权重与 Flash VAE），请前往「模型中心」一键下载「RelayVSR 2x 极速超清增强包」后再试。",
            ));
        }
        return Ok(spec.to_string());
    }

    if base.starts_with("seedvr2") {
        let is_7b = base.contains("7b");
        let has_matching_dit = inv
            .upscalers
            .iter()
            .chain(inv.diffusion_models.iter())
            .any(|m| {
                let low = m.to_ascii_lowercase();
                low.contains("seedvr2")
                    && !low.contains("vae")
                    && !low.contains("fp8")
                    && if is_7b { low.contains("7b") } else { low.contains("3b") }
            });
        if !inv.has_seedvr2 || !has_matching_dit {
            let pack_name = if is_7b {
                "SeedVR2 7B Sharp 旗舰细节超清包（INT8）"
            } else {
                "SeedVR2 3B 质感超清增强包（INT8）"
            };
            let fallback_hint = if inv.has_relayvsr {
                "当前已就绪「RelayVSR 2x」，可直接切换为 RelayVSR 2x，或"
            } else {
                "请"
            };
            return Err(AppError::msg(format!(
                "未检测到 TELA 兼容的 SeedVR2 超分权重或配套 EMA VAE（不支持 FP8/GGUF）。{fallback_hint}前往「模型中心 → 高清放大」一键下载「{pack_name}」。"
            )));
        }
        return Ok(spec.to_string());
    }

    // 自定义 safetensors 文件名
    let found = inv
        .upscalers
        .iter()
        .chain(inv.diffusion_models.iter())
        .any(|m| {
            let low = m.to_ascii_lowercase();
            low == base || low == format!("{base}.safetensors")
        });
    if !found {
        return Err(AppError::msg(format!(
            "未找到超分模型「{spec}」，请确认权重已放置在 upscale_models/ 目录中。"
        )));
    }
    Ok(spec.to_string())
}

/// 判断 loras/ 内的特殊适配器（DWD / CodecOPSD / TaoMate），避免被误当普通 :fold 风格 LoRA 挂载
pub fn is_special_non_style_lora(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("dwd_adapter")
        || low.contains("pi_h3")
        || low.contains("codecopsd")
        || low.contains("taomate_refvsr")
}

/// 为静帧生图 / 修图解析可用的已安装主模型（支持用户显式指定 "auto" | "h3_image" | "ideogram" 或具体文件名）
pub fn resolve_image_model(
    inv: &ModelInventory,
    requested: Option<&str>,
    is_edit: bool,
) -> Option<String> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let low = raw.to_ascii_lowercase();
        if low != "auto" {
            if low == "ideogram" || low.contains("ideogram") {
                if let Some(m) = inv
                    .default_ideogram
                    .clone()
                    .or_else(|| pick_best(&inv.diffusion_models, &["ideogram_4.6", "ideogram-4.6"]))
                {
                    return Some(m);
                }
            } else if low == "h3_image" || low == "h3-image" || low.contains("h3_image") {
                if let Some(m) = inv.default_h3_image.clone().or_else(|| {
                    pick_best(
                        &inv.diffusion_models,
                        &["minimax_h3_image", "minimax-h3-image", "h3-image"],
                    )
                }) {
                    return Some(m);
                }
            } else if let Some(exact) = inv
                .diffusion_models
                .iter()
                .find(|m| m.eq_ignore_ascii_case(raw))
            {
                return Some(exact.clone());
            } else {
                return Some(raw.to_string());
            }
        }
    }
    pick_best_image_model(inv, is_edit)
}

/// 为静帧生图 / 修图解析可用的已安装主模型（确保 CLI 回退时必传 `--checkpoint`，绝不回落到不存在的 default.txt）
pub fn pick_best_image_model(inv: &ModelInventory, is_edit: bool) -> Option<String> {
    if is_edit {
        if let Some(ideo) = inv
            .default_ideogram
            .clone()
            .or_else(|| pick_best(&inv.diffusion_models, &["ideogram_4.6", "ideogram-4.6"]))
        {
            return Some(ideo);
        }
    }
    if let Some(h3_img) = inv.default_h3_image.clone().or_else(|| {
        pick_best(
            &inv.diffusion_models,
            &["minimax_h3_image", "minimax-h3-image", "h3-image"],
        )
    }) {
        return Some(h3_img);
    }
    if let Some(ideo) = inv
        .default_ideogram
        .clone()
        .or_else(|| pick_best(&inv.diffusion_models, &["ideogram_4.6", "ideogram-4.6"]))
    {
        return Some(ideo);
    }
    inv.default_ref2va
        .clone()
        .or_else(|| inv.default_fl2va.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_inv() -> ModelInventory {
        ModelInventory {
            diffusion_models: vec![],
            text_encoders: vec![],
            vaes: vec![],
            loras: vec![],
            upscalers: vec![],
            model_patches: vec![],
            refmods: vec![],
            has_ref2va: false,
            has_fl2va: false,
            has_h3_image: false,
            has_ideogram: false,
            has_viggle_remake: false,
            has_viggle_remake_swap: false,
            has_viggle_remake_edit: false,
            has_fasth3: false,
            has_controlnet: false,
            has_pih3: false,
            has_pih3_4step: false,
            has_pih3_2step: false,
            has_anyflow2: false,
            has_codecopsd: false,
            has_latent_upscaler_3d: false,
            has_taomate_refvsr: false,
            has_video_vae_fp16: false,
            has_text_encoder: false,
            has_video_vae: false,
            has_audio_vae: false,
            has_image_vae: false,
            has_preview_tae: false,
            has_relayvsr: false,
            has_relayvsr_x4: false,
            has_seedvr2: false,
            has_seedvr2_3b: false,
            has_seedvr2_7b: false,
            default_ref2va: None,
            default_fl2va: None,
            default_fasth3: None,
            default_viggle_swap: None,
            default_viggle_edit: None,
            default_controlnet: None,
            default_h3_image: None,
            default_ideogram: None,
            default_ref2va_turbo: None,
            default_fl2va_turbo: None,
            default_anyflow2_ref2va: None,
            default_anyflow2_t2va: None,
            default_pih3_4step: None,
            default_pih3_2step: None,
            default_codecopsd: None,
            default_latent_upscaler_3d: None,
            default_taomate_adapter: None,
            default_taomate_upsampler: None,
            video_ready: false,
            missing_for_video: vec![],
        }
    }

    #[test]
    fn test_validate_upscaler_ready_rejects_missing_seedvr2_and_accepts_relayvsr() {
        let mut inv = empty_inv();
        inv.upscalers = vec!["relayvsr_x2_lightx2v_int8_convrot.safetensors".into()];
        inv.vaes = vec!["relayvsr_flash_vae_x2_fp32.safetensors".into()];
        inv.has_relayvsr = true;
        inv.has_seedvr2 = false;

        assert_eq!(validate_upscaler_ready(&inv, "relayvsr").unwrap(), "relayvsr");
        assert_eq!(validate_upscaler_ready(&inv, "").unwrap(), "relayvsr");
        let err = validate_upscaler_ready(&inv, "seedvr2").unwrap_err().to_string();
        assert!(err.contains("SeedVR2"));
        assert!(err.contains("RelayVSR 2x"));

        // TaoMate-RefVSR requires adapter + upsampler + video model
        assert!(validate_upscaler_ready(&inv, "taomate_refvsr").is_err());
        inv.has_taomate_refvsr = true;
        assert_eq!(
            validate_upscaler_ready(&inv, "taomate_refvsr").unwrap(),
            "taomate_refvsr"
        );
    }

    #[test]
    fn test_validate_upscaler_ready_rejects_fp8_seedvr2() {
        let mut inv = empty_inv();
        inv.upscalers = vec!["seedvr2_ema_3b_fp8_e4m3fn.safetensors".into()];
        inv.vaes = vec!["seedvr2_ema_vae_fp16.safetensors".into()];
        inv.has_seedvr2 = true; // even if flag were true, matching dit rejects fp8
        let err = validate_upscaler_ready(&inv, "seedvr2").unwrap_err().to_string();
        assert!(err.contains("SeedVR2"));
    }

    #[test]
    fn test_pick_best_image_model_prefers_dedicated_then_ref2va() {
        let mut inv = empty_inv();
        inv.default_ref2va = Some("minimax_h3_ref2va_pruned_int8_convrot.safetensors".into());
        assert_eq!(
            pick_best_image_model(&inv, true).as_deref(),
            Some("minimax_h3_ref2va_pruned_int8_convrot.safetensors")
        );

        inv.diffusion_models
            .push("minimax_h3_image_pruned_int8_convrot.safetensors".into());
        assert_eq!(
            pick_best_image_model(&inv, false).as_deref(),
            Some("minimax_h3_image_pruned_int8_convrot.safetensors")
        );

        inv.diffusion_models
            .push("ideogram_4.6_int8_convrot.safetensors".into());
        assert_eq!(
            pick_best_image_model(&inv, true).as_deref(),
            Some("ideogram_4.6_int8_convrot.safetensors")
        );
    }

    #[test]
    fn test_compute_recommendation_allows_same_cuda_major_minor_compat() {
        // CUDA 13.3 宿主机驱动 + CUDA 13.4 运行时，kernel_image_ok = true 时不应误报驱动偏低
        let rec = compute_recommendation(
            "RTX 4090",
            89,
            true,
            true,
            "",
            13030,
            13040,
            24109,
            49152,
            true,
        );
        assert!(rec.warnings.is_empty(), "unexpected warnings: {:?}", rec.warnings);

        // 跨大版本（CUDA 12.x 驱动运行 CUDA 13.4）必须给出警告
        let old_major = compute_recommendation(
            "RTX 4090",
            89,
            true,
            true,
            "",
            12080,
            13040,
            24109,
            49152,
            true,
        );
        assert!(old_major.warnings.iter().any(|w| w.contains("驱动版本偏低")));

        // 同大版本但内核校验未通过时仍应警告
        let bad_kernel = compute_recommendation(
            "RTX 4090",
            89,
            true,
            false,
            "ptx mismatch",
            13030,
            13040,
            24109,
            49152,
            true,
        );
        assert!(bad_kernel.warnings.iter().any(|w| w.contains("驱动版本偏低")));
    }
}
