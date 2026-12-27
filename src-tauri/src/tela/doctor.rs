//! 硬件与环境自检：调用 `tela doctor --json` 解析显卡架构、驱动、显存、内存与模型资产，
//! 自动为普通用户推荐最佳显存档位与量化方案。

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::{AppError, AppResult};
use crate::paths::{AppConfig, AppPaths};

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
    pub refmods: Vec<String>,
    pub has_ref2va: bool,
    pub has_fl2va: bool,
    pub has_h3_image: bool,
    pub has_ideogram: bool,
    pub has_text_encoder: bool,
    pub has_video_vae: bool,
    pub has_audio_vae: bool,
    pub has_image_vae: bool,
    pub has_preview_tae: bool,
    pub has_relayvsr: bool,
    pub has_seedvr2: bool,
    pub default_ref2va: Option<String>,
    pub default_fl2va: Option<String>,
    pub default_ref2va_turbo: Option<String>,
    pub default_fl2va_turbo: Option<String>,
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
                summary: "请检查 runtime/tela/bin/tela.exe 是否完整。".to_string(),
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

    Ok(DoctorReport {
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
    })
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
    if driver_ver > 0 && runtime_ver > 0 && driver_ver < runtime_ver {
        warnings.push("当前显卡驱动版本偏低，请更新至最新 NVIDIA Game Ready / Studio 驱动。".to_string());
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
    let refmods = collect_safetensors(&roots, &["refmods"]);

    let default_ref2va = pick_best(
        &diffusion_models,
        &["ref2va", "minimax_h3_ref2va", "minimax-h3-ref2va"],
    );
    let default_fl2va = pick_best(
        &diffusion_models,
        &["fl2va", "minimax_h3_fl2va", "minimax-h3-fl2va"],
    );
    let has_h3_image = diffusion_models
        .iter()
        .any(|m| m.to_lowercase().contains("minimax_h3_image") || m.to_lowercase().contains("h3-image"));
    let has_ideogram = diffusion_models
        .iter()
        .any(|m| m.to_lowercase().contains("ideogram_4.6") || m.to_lowercase().contains("ideogram-4.6"));

    let has_text_encoder = text_encoders
        .iter()
        .any(|m| m.to_lowercase().contains("qwen3vl"));
    let has_video_vae = vaes
        .iter()
        .any(|m| m.to_lowercase().contains("minimax_h3_video_vae") && m.to_lowercase().contains("int8"));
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
    let has_relayvsr = upscalers
        .iter()
        .any(|m| m.to_lowercase().contains("relayvsr"));
    let has_seedvr2 = upscalers
        .iter()
        .any(|m| m.to_lowercase().contains("seedvr2"));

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
        refmods,
        has_ref2va: default_ref2va.is_some(),
        has_fl2va: default_fl2va.is_some(),
        has_h3_image,
        has_ideogram,
        has_text_encoder,
        has_video_vae: has_video_vae_any,
        has_audio_vae,
        has_image_vae,
        has_preview_tae,
        has_relayvsr,
        has_seedvr2,
        default_ref2va,
        default_fl2va,
        default_ref2va_turbo,
        default_fl2va_turbo,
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
