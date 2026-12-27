//! 快速创作工作坊（Quick Studio Lab）后端：
//! 支持新手一屏快速出片（视频生成 / 原生静帧生图与修图 / 独立 2x 超清放大），
//! 全部资产落盘至 outputs/quick/（零 base64），支持历史记录清理与一键转入导演台精剪。

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::events::AppEventSink;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::history::{self, GenerationRecord};
use crate::media::ffmpeg;
use crate::media::server::LocalMediaServer;
use crate::paths::{AppConfig, AppPaths};
use crate::project::store::{self, now_ms};
use crate::project::types::{DirectorAsset, DirectorMediaRef, DirectorProject, DirectorShotTake};
use crate::tela::client::{
    extract_tela_error, is_http_option_disallowed, is_ledger_gate_bug, is_vram_oom_error,
    requires_cli_render, run_tela_cli_render, translate_common_error, JobProgressEvent,
    RenderController,
};
use crate::tela::compiler::{
    compute_canvas_dimensions, compute_image_dimensions, is_4bit_model, is_fasth3_model,
    snap_minimax_frames, AUTO_WINDOW_TRIGGER_FRAMES, DEFAULT_AUTO_WINDOW_FRAMES,
    DEFAULT_AUTO_WINDOW_OVERLAP, DEFAULT_NEGATIVE_PROMPT, MAX_SHOT_DURATION_SEC,
};
use crate::tela::doctor::{
    resolve_image_model, scan_model_inventory, validate_upscaler_ready, ModelInventory,
};
use crate::tela::supervisor::TelaSupervisor;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickOutputItem {
    pub id: String,
    pub kind: String, // "video" | "image" | "upscale"
    pub prompt: String,
    pub rel_path: String,
    #[serde(default)]
    pub thumb_rel_path: Option<String>,
    #[serde(default)]
    pub source_rel_path: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub wall_ms: Option<f64>,
    pub created_at: i64,
}

/// TELA MiniMax-H3 全能参考各媒介上限（对齐 C++ `stages.h` k_max_guides=16 / k_max_audio_refs=16）
pub const MAX_QUICK_REF_IMAGES: usize = 16;
pub const MAX_QUICK_REF_VIDEOS: usize = 16;
pub const MAX_QUICK_REF_AUDIOS: usize = 16;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickVideoRequest {
    pub prompt: String,
    pub aspect_ratio: String,
    pub duration_sec: f64,
    pub preset: String, // "turbo_draft" | "spectral_fast" | "standard" | "master_vsr"
    pub audio_mode: String, // "generate" | "mute"
    #[serde(default)]
    pub ref_mode: Option<String>, // "none" | "keyframes" | "omni"
    #[serde(default)]
    pub first_frame_path: Option<String>,
    #[serde(default)]
    pub last_frame_path: Option<String>,
    #[serde(default)]
    pub ref_image_paths: Vec<String>,
    #[serde(default)]
    pub ref_video_paths: Vec<String>,
    #[serde(default)]
    pub ref_audio_paths: Vec<String>,
    #[serde(default)]
    pub seed: Option<i64>,
    /// 极速加速引擎："auto" | "anyflow2" | "pih3_4step" | "pih3_2step" | "fasth3"
    #[serde(default)]
    pub turbo_engine: Option<String>,
    /// 潜空间 3D 2x 精修开关（需已安装 minimax_h3_latent_upscaler_3d）
    #[serde(default)]
    pub latent_upscale: Option<bool>,
    /// CodecOPSD 参考视频词元压缩加速开关（仅全能参考带视频且 ≤15s 时生效）
    #[serde(default)]
    pub codec_opsd: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickImageRequest {
    pub mode: String, // "generate" | "edit"
    pub prompt: String,
    pub aspect_ratio: String,
    #[serde(default = "default_img_mp")]
    pub megapixels: f64,
    #[serde(default)]
    pub source_image_path: Option<String>,
    /// 多图参考路径（支持 Ideogram 4.6 多参考图融合与修图）
    #[serde(default)]
    pub ref_image_paths: Vec<String>,
    #[serde(default)]
    pub snapback: Option<bool>,
    #[serde(default)]
    pub seed: Option<i64>,
    /// 可选指定生图模型："auto" | "h3_image" | "ideogram" 或具体 safetensors 文件名
    #[serde(default)]
    pub model: Option<String>,
}

fn default_img_mp() -> f64 {
    1.0
}

fn quick_dir(paths: &AppPaths) -> PathBuf {
    paths.outputs_dir.join("quick")
}

fn history_json_path(paths: &AppPaths) -> PathBuf {
    quick_dir(paths).join("history.json")
}

pub fn list_history(paths: &AppPaths) -> AppResult<Vec<QuickOutputItem>> {
    let p = history_json_path(paths);
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&p)?;
    let mut items: Vec<QuickOutputItem> = serde_json::from_str(&raw).unwrap_or_default();
    items.retain(|it| {
        paths
            .resolve_safe_rel_path(&it.rel_path)
            .map(|abs| abs.is_file())
            .unwrap_or(false)
    });
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(items)
}

fn save_history(paths: &AppPaths, items: &[QuickOutputItem]) -> AppResult<()> {
    let dir = quick_dir(paths);
    fs::create_dir_all(&dir)?;
    let p = history_json_path(paths);
    let tmp = dir.join("history.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(items)?)?;
    fs::rename(&tmp, &p)?;
    Ok(())
}

fn push_history_item(paths: &AppPaths, item: QuickOutputItem) -> AppResult<QuickOutputItem> {
    let mut items = list_history(paths)?;
    items.insert(0, item.clone());
    items.truncate(120);
    save_history(paths, &items)?;
    Ok(item)
}

pub fn delete_history_item(paths: &AppPaths, item_id: &str) -> AppResult<()> {
    let mut items = list_history(paths)?;
    if let Some(pos) = items.iter().position(|x| x.id == item_id) {
        let removed = items.remove(pos);
        for rel in [
            Some(removed.rel_path),
            removed.thumb_rel_path,
            removed.source_rel_path,
        ]
        .into_iter()
        .flatten()
        {
            if rel.starts_with("outputs/quick/") {
                if let Ok(abs) = paths.resolve_safe_rel_path(&rel) {
                    if abs.is_file() {
                        let _ = fs::remove_file(abs);
                    }
                }
            }
        }
        save_history(paths, &items)?;
    }
    Ok(())
}

fn resolve_input_path(paths: &AppPaths, path_or_rel: &str) -> AppResult<PathBuf> {
    let trimmed = path_or_rel.trim();
    let direct = PathBuf::from(trimmed);
    if direct.is_file() {
        return Ok(direct);
    }
    let rel = paths.resolve_safe_rel_path(trimmed)?;
    if rel.is_file() {
        return Ok(rel);
    }
    Err(AppError::msg(format!("找不到输入文件: {trimmed}")))
}

/// 将外部选择的参考图片/视频/音频落盘至 `outputs/quick/inputs/` 并按内容哈希流式去重，返回安全相对路径（零 base64）
pub fn stage_quick_input(paths: &AppPaths, source_path: &str) -> AppResult<String> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::msg("未指定输入文件路径"));
    }
    // 若已是受控目录内有效相对路径，直接复用
    if !trimmed.contains(':') && !trimmed.starts_with('/') {
        if let Ok(existing) = paths.resolve_safe_rel_path(trimmed) {
            if existing.is_file() {
                return Ok(trimmed.replace('\\', "/"));
            }
        }
    }
    let src_abs = resolve_input_path(paths, trimmed)?;
    let mut reader = fs::File::open(&src_abs)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    drop(reader);
    let hash_hex = hex::encode(hasher.finalize());
    let short_hash = &hash_hex[..16];

    let ext = src_abs
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| {
            matches!(
                s.as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "bmp"
                    | "mp4"
                    | "mov"
                    | "mkv"
                    | "webm"
                    | "avi"
                    | "wav"
                    | "mp3"
                    | "flac"
                    | "aac"
                    | "m4a"
                    | "ogg"
            )
        })
        .unwrap_or_else(|| "png".to_string());

    let inputs_dir = quick_dir(paths).join("inputs");
    fs::create_dir_all(&inputs_dir)?;
    let dst = inputs_dir.join(format!("in_{short_hash}.{ext}"));
    if !dst.is_file() {
        fs::copy(&src_abs, &dst)?;
    }
    paths.cleanup_uploaded_temp_file(&src_abs);
    paths
        .to_rel_path(&dst)
        .ok_or_else(|| AppError::msg("计算暂存参考素材相对路径失败"))
}

fn is_image_file_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp"
            )
        })
        .unwrap_or(false)
}

fn is_image_rel_path(rel: &str) -> bool {
    is_image_file_path(Path::new(rel.trim()))
}

struct QuickHistoryCtx {
    task_kind: String,
    aspect_ratio: Option<String>,
    ref_mode: Option<String>,
    first_frame_rel: Option<String>,
    last_frame_rel: Option<String>,
    ref_image_rels: Vec<String>,
    ref_video_rels: Vec<String>,
    ref_audio_rels: Vec<String>,
    upscaler: Option<String>,
    turbo_engine: Option<String>,
    latent_upscale: Option<bool>,
    codec_opsd: Option<bool>,
    upscale_prompt: Option<String>,
    upscale_denoise: Option<f64>,
    history_source: String,
}

#[allow(clippy::too_many_arguments)]
pub async fn run_quick_video(
    app: &AppEventSink,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    req: QuickVideoRequest,
) -> AppResult<QuickOutputItem> {
    run_quick_video_with_source(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        req,
        "quick_lab",
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_quick_video_with_source(
    app: &AppEventSink,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    req: QuickVideoRequest,
    history_source: &str,
) -> AppResult<QuickOutputItem> {
    if req.prompt.trim().is_empty() {
        return Err(AppError::msg("请输入视频画面描述"));
    }

    let raw_ff = req
        .first_frame_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let raw_lf = req
        .last_frame_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let raw_refs: Vec<&str> = req
        .ref_image_paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(MAX_QUICK_REF_IMAGES)
        .collect();
    let raw_ref_videos: Vec<&str> = req
        .ref_video_paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(MAX_QUICK_REF_VIDEOS)
        .collect();
    let raw_ref_audios: Vec<&str> = req
        .ref_audio_paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(MAX_QUICK_REF_AUDIOS)
        .collect();
    let has_any_omni_ref =
        !raw_refs.is_empty() || !raw_ref_videos.is_empty() || !raw_ref_audios.is_empty();

    // 校验首尾帧与全能参考互斥逻辑：
    // FL2VA 专精首尾帧过渡，Ref2VA 专精全能多模态参考（图片/视频/音频），二者底层权重与 LoRA 不同，不能同时生效。
    let effective_ref_mode = match req.ref_mode.as_deref().map(str::trim) {
        Some("none") => "none",
        Some("keyframes") => "keyframes",
        Some("omni") => "omni",
        _ => {
            if (raw_ff.is_some() || raw_lf.is_some()) && has_any_omni_ref {
                return Err(AppError::msg(
                    "首尾帧与全能参考为互斥模式，无法同时生效，请切换为其中一种模式后再试",
                ));
            }
            if has_any_omni_ref {
                "omni"
            } else if raw_ff.is_some() || raw_lf.is_some() {
                "keyframes"
            } else {
                "none"
            }
        }
    };

    let inv = scan_model_inventory(paths, cfg);
    let turbo_engine = req
        .turbo_engine
        .as_deref()
        .map(str::trim)
        .unwrap_or("auto");
    let wants_fasth3 =
        req.preset == "turbo_draft" && turbo_engine == "fasth3" && effective_ref_mode != "keyframes";
    let use_ref2va = effective_ref_mode == "omni" && has_any_omni_ref;
    let model = if wants_fasth3 {
        inv.default_fasth3
            .clone()
            .or_else(|| inv.default_ref2va.clone())
            .or_else(|| inv.default_fl2va.clone())
    } else if use_ref2va {
        inv.default_ref2va
            .clone()
            .or_else(|| inv.default_fl2va.clone())
    } else {
        inv.default_fl2va
            .clone()
            .or_else(|| inv.default_ref2va.clone())
    }
    .ok_or_else(|| AppError::msg("未找到可用的视频主模型，请先在「模型中心」安装或关联"))?;

    let is_fasth3 = is_fasth3_model(&model);
    let is_ref2va = model.to_ascii_lowercase().contains("ref2va") || is_fasth3;
    let mp = match req.preset.as_str() {
        "standard" | "master_vsr" => 0.72,
        _ => 0.45,
    };
    let (width, height) = compute_canvas_dimensions(&req.aspect_ratio, mp, 864, 480);
    let frames = snap_minimax_frames(req.duration_sec, 24);
    let seed = req
        .seed
        .filter(|&s| s > 0)
        .unwrap_or_else(|| (rand::random::<u32>() as i64 % 2_000_000_000) + 1);

    let mut body = json!({
        "model": model,
        "prompt": req.prompt.trim(),
        "width": width,
        "height": height,
        "frames": frames,
        "seed": seed,
        "preview": "auto",
        "pix_fmt": "yuv420p",
        "audio": if req.audio_mode == "mute" { "none" } else { "generate" }
    });
    let obj = body.as_object_mut().unwrap();

    let mut first_frame_rel: Option<String> = None;
    let mut last_frame_rel: Option<String> = None;
    let mut ref_image_rels: Vec<String> = Vec::new();
    let mut ref_video_rels: Vec<String> = Vec::new();
    let mut ref_audio_rels: Vec<String> = Vec::new();

    if effective_ref_mode == "keyframes" {
        if let Some(ff) = raw_ff {
            let p = resolve_input_path(paths, ff)?;
            first_frame_rel = stage_quick_input(paths, ff).ok().or_else(|| paths.to_rel_path(&p));
            obj.insert("first_frame".into(), json!(p.to_string_lossy().to_string()));
        }
        if let Some(lf) = raw_lf {
            let p = resolve_input_path(paths, lf)?;
            last_frame_rel = stage_quick_input(paths, lf).ok().or_else(|| paths.to_rel_path(&p));
            obj.insert("last_frame".into(), json!(p.to_string_lossy().to_string()));
        }
    } else if effective_ref_mode == "omni" && has_any_omni_ref {
        if !raw_refs.is_empty() {
            let mut refs = Vec::new();
            for rp in raw_refs {
                let p = resolve_input_path(paths, rp)?;
                if let Ok(rel) = stage_quick_input(paths, rp) {
                    ref_image_rels.push(rel);
                } else if let Some(rel) = paths.to_rel_path(&p) {
                    ref_image_rels.push(rel);
                }
                refs.push(p.to_string_lossy().to_string());
            }
            obj.insert("images".into(), json!(refs));
        }
        if !raw_ref_videos.is_empty() {
            let mut vids = Vec::new();
            for vp in raw_ref_videos {
                let p = resolve_input_path(paths, vp)?;
                if let Ok(rel) = stage_quick_input(paths, vp) {
                    ref_video_rels.push(rel);
                } else if let Some(rel) = paths.to_rel_path(&p) {
                    ref_video_rels.push(rel);
                }
                vids.push(p.to_string_lossy().to_string());
            }
            obj.insert("videos".into(), json!(vids));
        }
        if !raw_ref_audios.is_empty() {
            let mut auds = Vec::new();
            for ap in raw_ref_audios {
                let p = resolve_input_path(paths, ap)?;
                if let Ok(rel) = stage_quick_input(paths, ap) {
                    ref_audio_rels.push(rel);
                } else if let Some(rel) = paths.to_rel_path(&p) {
                    ref_audio_rels.push(rel);
                }
                auds.push(p.to_string_lossy().to_string());
            }
            obj.insert("audios".into(), json!(auds));
        }
    }

    let task_kind = if effective_ref_mode == "omni" && has_any_omni_ref {
        if !ref_video_rels.is_empty() && !ref_image_rels.is_empty() {
            "rv2v"
        } else if !ref_video_rels.is_empty() {
            "v2v"
        } else {
            "r2v"
        }
    } else if first_frame_rel.is_some() && last_frame_rel.is_some() {
        "fl2v"
    } else if first_frame_rel.is_some() || last_frame_rel.is_some() {
        "i2v"
    } else {
        "t2v"
    };

    let use_branch_lora = is_4bit_model(&model, &cfg.quant_profile);
    let has_keyframes = first_frame_rel.is_some() || last_frame_rel.is_some();
    let has_ref_videos = !ref_video_rels.is_empty();
    let want_latent = req.latent_upscale.unwrap_or(false);
    let want_codec_opsd = req.codec_opsd.unwrap_or(false);
    let active_upscaler = apply_quick_video_preset_options(
        obj,
        &req.preset,
        turbo_engine,
        want_latent,
        want_codec_opsd,
        frames,
        is_ref2va,
        is_fasth3,
        use_branch_lora,
        has_keyframes,
        has_ref_videos,
        &inv,
    )?;

    let _gpu_guard = controller.acquire_gpu("快速创作视频").await;
    submit_quick_video_job(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        "video",
        req.prompt.trim(),
        &body,
        None,
        Some(seed),
        Some(req.preset),
        Some(model),
        "快速创作视频",
        QuickHistoryCtx {
            task_kind: task_kind.into(),
            aspect_ratio: Some(req.aspect_ratio),
            ref_mode: Some(effective_ref_mode.into()),
            first_frame_rel,
            last_frame_rel,
            ref_image_rels,
            ref_video_rels,
            ref_audio_rels,
            upscaler: active_upscaler,
            turbo_engine: Some(turbo_engine.to_string()),
            latent_upscale: Some(want_latent),
            codec_opsd: Some(want_codec_opsd),
            upscale_prompt: None,
            upscale_denoise: None,
            history_source: history_source.into(),
        },
    )
    .await
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickUpscaleOptions {
    /// 目标放大倍率（SeedVR2 支持 1.5 / 2.0 / 3.0 / 4.0；RelayVSR 由权重决定 2x 或 4x）
    #[serde(default)]
    pub scale: Option<f64>,
    /// RelayVSR 细节锐化强度（0.0..=1.0）
    #[serde(default)]
    pub detail: Option<f64>,
    /// RelayVSR 视频刷新间隔帧数（>= 1，仅视频有效）
    #[serde(default)]
    pub interval: Option<u32>,
    /// SeedVR2 色彩校正算法："lab" | "wavelet" | "adain" | "off"
    #[serde(default)]
    pub color_fix: Option<String>,
    /// SeedVR2 纹理细节注入幅度（0.0..=0.5）
    #[serde(default)]
    pub noise: Option<f64>,
    /// SeedVR2 显存分块尺寸（像素，如 512 / 768 / 1024）
    #[serde(default)]
    pub tile: Option<u32>,
    /// SeedVR2 分块重叠像素（如 32 / 64 / 96）
    #[serde(default)]
    pub tile_overlap: Option<u32>,
    /// SeedVR2 视频时序批帧数（自动对齐 4k+1，如 5 / 9 / 13 / 17；仅视频有效）
    #[serde(default)]
    pub batch: Option<u32>,
    /// SeedVR2 视频时序重叠帧数（0..=4；仅视频有效）
    #[serde(default)]
    pub overlap: Option<u32>,
    /// 随机种子（> 0 时固定）
    #[serde(default)]
    pub seed: Option<i64>,
    /// TaoMate-RefVSR 引导精修提示词（仅视频）
    #[serde(default)]
    pub prompt: Option<String>,
    /// TaoMate-RefVSR 精修重绘幅度（0.15..=0.85）
    #[serde(default)]
    pub denoise: Option<f64>,
    /// TaoMate-RefVSR 步数（1 或 2）
    #[serde(default)]
    pub steps: Option<u32>,
}

fn format_scale_token(scale: f64) -> String {
    let clamped = scale.clamp(1.2, 4.0);
    if (clamped - clamped.round()).abs() < 0.05 {
        format!("{}", clamped.round() as u32)
    } else {
        let s = format!("{clamped:.1}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// 根据 TELA 0.6.1 各超分引擎实测支持的修饰符白名单，构造精确的 `--upscaler` 规格串与展示倍率标签
pub fn build_upscaler_spec(
    base_spec: &str,
    is_still_image: bool,
    opts: &QuickUpscaleOptions,
) -> (String, String) {
    let trimmed = base_spec.trim();
    let base_low = trimmed
        .split(':')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();

    if base_low == "taomate_refvsr" {
        return ("taomate_refvsr".to_string(), "RefVSR 2x".to_string());
    }

    let mut parts: Vec<String> = vec![trimmed.to_string()];

    if base_low.starts_with("relayvsr") {
        // RelayVSR 实测支持：x2, x4, detail=, interval=, vae=, quant=, seed=
        if let Some(detail) = opts.detail.filter(|v| v.is_finite()) {
            let d = detail.clamp(0.0, 1.0);
            parts.push(format!("detail={d:.2}"));
        }
        if !is_still_image {
            if let Some(interval) = opts.interval.filter(|&v| v >= 1) {
                parts.push(format!("interval={}", interval.clamp(1, 64)));
            }
        }
        if let Some(seed) = opts.seed.filter(|&s| s > 0) {
            parts.push(format!("seed={seed}"));
        }
        let scale_label = if base_low.contains("x4") { "4x" } else { "2x" }.to_string();
        return (parts.join(":"), scale_label);
    }

    if base_low.starts_with("seedvr2") {
        // SeedVR2 实测支持：x<scale>, vae=, quant=, color-fix=, batch=, overlap=, tile=, tile-overlap=, noise=, seed=
        let mut scale_label = "2x".to_string();
        if let Some(scale) = opts.scale.filter(|v| v.is_finite() && *v > 1.05) {
            let tok = format_scale_token(scale);
            scale_label = format!("{tok}x");
            if !trimmed.contains(":x") {
                parts.push(format!("x{tok}"));
            }
        }
        if let Some(cf) = opts
            .color_fix
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .filter(|s| matches!(s.as_str(), "lab" | "wavelet" | "adain" | "off"))
        {
            parts.push(format!("color-fix={cf}"));
        }
        if let Some(noise) = opts.noise.filter(|v| v.is_finite() && *v >= 0.0) {
            let n = noise.clamp(0.0, 0.5);
            parts.push(format!("noise={n:.2}"));
        }
        if let Some(tile) = opts.tile.filter(|&v| v >= 256) {
            let t = tile.clamp(256, 2048);
            parts.push(format!("tile={t}"));
            if let Some(tov) = opts.tile_overlap.filter(|&v| v > 0) {
                parts.push(format!("tile-overlap={}", tov.clamp(16, t / 2)));
            }
        }
        if !is_still_image {
            if let Some(batch) = opts.batch.filter(|&v| v >= 5) {
                // SeedVR2 要求 batch_frames = 4n + 1
                let snapped = ((((batch.clamp(5, 33) - 1) as f64 / 4.0).round() as u32) * 4 + 1)
                    .clamp(5, 33);
                parts.push(format!("batch={snapped}"));
            }
            if let Some(ov) = opts.overlap {
                parts.push(format!("overlap={}", ov.min(4)));
            }
        }
        if let Some(seed) = opts.seed.filter(|&s| s > 0) {
            parts.push(format!("seed={seed}"));
        }
        return (parts.join(":"), scale_label);
    }

    let scale_label = if base_low.contains("x4") { "4x" } else { "2x" }.to_string();
    (parts.join(":"), scale_label)
}

#[allow(clippy::too_many_arguments)]
pub async fn run_quick_upscale(
    app: &AppEventSink,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    source_path: &str,
    upscaler: &str,
    options: QuickUpscaleOptions,
) -> AppResult<QuickOutputItem> {
    run_quick_upscale_with_source(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        source_path,
        upscaler,
        options,
        "quick_lab",
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_quick_upscale_with_source(
    app: &AppEventSink,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    source_path: &str,
    upscaler: &str,
    options: QuickUpscaleOptions,
    history_source: &str,
) -> AppResult<QuickOutputItem> {
    let src_abs = resolve_input_path(paths, source_path)?;
    let is_still_image = is_image_file_path(&src_abs);
    // 先校验目标超分引擎及配套 VAE 是否完整安装，避免复制大文件或触发服务端误报 prompt 缺失
    let inv = scan_model_inventory(paths, cfg);
    let up_base = validate_upscaler_ready(&inv, upscaler)?;

    if up_base == "taomate_refvsr" && is_still_image {
        return Err(AppError::msg(
            "TaoMate-RefVSR 为视频潜空间引导超分引擎，静图超清放大请选择 RelayVSR 或 SeedVR2",
        ));
    }

    let (up_spec, scale_label) = build_upscaler_spec(&up_base, is_still_image, &options);

    // 拷贝一份轻量副本到 outputs/quick/sources 以便在前端 A/B 对比；若提交/渲染失败立即回收
    let src_dir = quick_dir(paths).join("sources");
    fs::create_dir_all(&src_dir)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let ext = src_abs
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or(if is_still_image { "png" } else { "mp4" });
    let copied_src = src_dir.join(format!("src_{uid}.{ext}"));
    fs::copy(&src_abs, &copied_src)?;
    paths.cleanup_uploaded_temp_file(&src_abs);
    let src_rel = paths.to_rel_path(&copied_src);

    let file_label = src_abs
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(if is_still_image { "本地图片" } else { "本地视频" })
        .to_string();

    // 分支 A：静图超清放大（RelayVSR 2x/4x / SeedVR2 3B/7B 原生直出 PNG，支持完整细节/倍率/色彩校正/分块参数）
    if is_still_image {
        let submitted_at = now_ms();
        let started = Instant::now();
        let item_id = format!("qu_{}", &Uuid::new_v4().simple().to_string()[..10]);
        let img_dir = quick_dir(paths).join("images");
        tokio::fs::create_dir_all(&img_dir).await?;
        let out_png = img_dir.join(format!("{item_id}.png"));
        let prompt_label = format!("{scale_label} 图片超清 · {file_label}");
        let shot_title = format!("图片 {scale_label} 超清");

        let body = json!({
            "refs": [copied_src.to_string_lossy().to_string()],
            "upscaler": up_spec,
            "options": []
        });

        let _gpu_guard = controller
            .acquire_gpu(format!("快速静图 {scale_label} 超清"))
            .await;
        let _ = app.emit(
            "tela://job-progress",
            JobProgressEvent {
                job_id: item_id.clone(),
                project_id: "quick_lab".into(),
                shot_id: "quick_lab".into(),
                shot_title: shot_title.clone(),
                status: "in_progress".into(),
                progress: 12,
                phase_label: format!("正在执行图片 {scale_label} 超清放大…"),
                elapsed_s: 0.0,
                preview_url: None,
                preview_seq: 0,
                error: None,
            },
        );

        let cli_res = run_tela_cli_render(
            Some(app),
            paths,
            supervisor,
            Some(controller),
            cfg,
            &body,
            &out_png,
            true,
            &item_id,
            "quick_lab",
            "quick_lab",
            &shot_title,
        )
        .await;
        let wall_ms = match cli_res {
            Ok(ms) => ms,
            Err(err) => {
                let _ = tokio::fs::remove_file(&out_png).await;
                let _ = fs::remove_file(&copied_src);
                let msg = err.to_string();
                let is_cancel = msg.contains("已取消");
                let _ = history::record_generation(
                    Some(app),
                    paths,
                    GenerationRecord {
                        id: history::new_record_id(),
                        source: history_source.into(),
                        source_label: history::source_label_for(history_source).into(),
                        media_kind: "image".into(),
                        task_kind: "upscale".into(),
                        task_label: history::task_label_for("upscale").into(),
                        status: if is_cancel { "cancelled" } else { "failed" }.into(),
                        submitted_at,
                        finished_at: now_ms(),
                        duration_ms: started.elapsed().as_millis() as i64,
                        project_id: None,
                        project_title: None,
                        shot_id: None,
                        shot_title: None,
                        take_id: None,
                        quick_item_id: None,
                        prompt: prompt_label,
                        negative_prompt: None,
                        model: Some(up_base.clone()),
                        preset: Some(format!("upscale:{up_spec}")),
                        aspect_ratio: None,
                        width: None,
                        height: None,
                        media_duration_sec: None,
                        fps: None,
                        frames: Some(1),
                        steps: None,
                        cfg: None,
                        sampler: None,
                        seed: options.seed,
                        audio_mode: None,
                        upscaler: Some(up_spec.clone()),
                        ref_mode: None,
                        first_frame_rel: None,
                        last_frame_rel: None,
                        ref_image_rels: Vec::new(),
                        ref_video_rels: Vec::new(),
                        ref_audio_rels: Vec::new(),
                        source_rel_path: None,
                        output_rel_path: None,
                        output_abs_path: None,
                        thumb_rel_path: None,
                        file_size_bytes: None,
                        execution_path: Some("cli_image_upscale".into()),
                        error: if is_cancel { None } else { Some(msg.clone()) },
                        extra_params: json!({
                            "upscaler": up_spec,
                            "upscaleOptions": options,
                            "vramBudget": cfg.vram_budget,
                            "quantProfile": cfg.quant_profile,
                        }),
                    },
                );
                let _ = app.emit(
                    "tela://job-progress",
                    JobProgressEvent {
                        job_id: item_id,
                        project_id: "quick_lab".into(),
                        shot_id: "quick_lab".into(),
                        shot_title,
                        status: if is_cancel { "cancelled" } else { "failed" }.into(),
                        progress: 0,
                        phase_label: if is_cancel { "已停止生成" } else { "超清放大失败" }.into(),
                        elapsed_s: started.elapsed().as_secs_f64(),
                        preview_url: None,
                        preview_seq: 0,
                        error: if is_cancel { None } else { Some(msg) },
                    },
                );
                return Err(err);
            }
        };

        let probed = ffmpeg::probe_video(paths, &out_png).await.ok();
        let rel_path = paths
            .to_rel_path(&out_png)
            .ok_or_else(|| AppError::msg("计算超清图片路径失败"))?;
        let item = push_history_item(
            paths,
            QuickOutputItem {
                id: item_id.clone(),
                kind: "upscale".into(),
                prompt: prompt_label.clone(),
                rel_path: rel_path.clone(),
                thumb_rel_path: None,
                source_rel_path: src_rel.clone(),
                width: probed.as_ref().map(|p| p.width),
                height: probed.as_ref().map(|p| p.height),
                duration_sec: None,
                preset: Some(format!("upscale:{up_spec}")),
                model: Some(up_base.clone()),
                seed: options.seed,
                wall_ms: Some(wall_ms),
                created_at: now_ms(),
            },
        )?;
        let _ = history::record_generation(
            Some(app),
            paths,
            GenerationRecord {
                id: history::new_record_id(),
                source: history_source.into(),
                source_label: history::source_label_for(history_source).into(),
                media_kind: "image".into(),
                task_kind: "upscale".into(),
                task_label: history::task_label_for("upscale").into(),
                status: "succeeded".into(),
                submitted_at,
                finished_at: now_ms(),
                duration_ms: wall_ms.round().max(0.0) as i64,
                project_id: None,
                project_title: None,
                shot_id: None,
                shot_title: None,
                take_id: None,
                quick_item_id: Some(item_id.clone()),
                prompt: prompt_label,
                negative_prompt: None,
                model: Some(up_base.clone()),
                preset: Some(format!("upscale:{up_spec}")),
                aspect_ratio: None,
                width: probed.as_ref().map(|p| p.width),
                height: probed.as_ref().map(|p| p.height),
                media_duration_sec: None,
                fps: None,
                frames: Some(1),
                steps: None,
                cfg: None,
                sampler: None,
                seed: options.seed,
                audio_mode: None,
                upscaler: Some(up_spec.clone()),
                ref_mode: None,
                first_frame_rel: None,
                last_frame_rel: None,
                ref_image_rels: Vec::new(),
                ref_video_rels: Vec::new(),
                ref_audio_rels: Vec::new(),
                source_rel_path: src_rel,
                output_rel_path: Some(rel_path),
                output_abs_path: None,
                thumb_rel_path: None,
                file_size_bytes: history::file_size_of_path(&out_png),
                execution_path: Some("cli_image_upscale".into()),
                error: None,
                extra_params: json!({
                    "upscaler": up_spec,
                    "upscaleOptions": options,
                    "vramBudget": cfg.vram_budget,
                    "quantProfile": cfg.quant_profile,
                }),
            },
        );
        let _ = app.emit(
            "tela://job-progress",
            JobProgressEvent {
                job_id: item_id,
                project_id: "quick_lab".into(),
                shot_id: "quick_lab".into(),
                shot_title,
                status: "completed".into(),
                progress: 100,
                phase_label: "图片超清完成".into(),
                elapsed_s: wall_ms / 1000.0,
                preview_url: None,
                preview_seq: 0,
                error: None,
            },
        );
        return Ok(item);
    }

    // 分支 B：TaoMate-RefVSR 提示词引导潜空间 2x 视频超分
    if up_base == "taomate_refvsr" {
        let base_model = inv
            .default_ref2va
            .clone()
            .or_else(|| inv.default_fl2va.clone())
            .ok_or_else(|| AppError::msg("TaoMate-RefVSR 需要已安装 MiniMax-H3 视频主模型"))?;
        let adapter = inv
            .default_taomate_adapter
            .clone()
            .ok_or_else(|| AppError::msg("未找到 taomate_refvsr_adapter LoRA 权重"))?;
        let upsampler_file = inv
            .default_taomate_upsampler
            .clone()
            .ok_or_else(|| AppError::msg("未找到 taomate_refvsr_upsampler 权重"))?;
        let probed = ffmpeg::probe_video(paths, &copied_src).await.ok();
        let (src_w, src_h, src_dur) = probed
            .map(|p| (p.width, p.height, p.duration_sec))
            .unwrap_or((864, 480, 5.0));
        let bw = (((src_w.max(256) as f64) / 32.0).round() as u32 * 32).clamp(256, 1280);
        let bh = (((src_h.max(256) as f64) / 32.0).round() as u32 * 32).clamp(256, 1280);
        let frames = snap_minimax_frames(src_dur.clamp(0.5, 15.0), 24);
        let eff_denoise = options.denoise.unwrap_or(0.5).clamp(0.15, 0.85);
        let eff_steps = options.steps.unwrap_or(2).clamp(1, 2);
        let user_prompt = options
            .prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let eff_prompt = user_prompt.unwrap_or("high detail, sharp textures, crisp cinematic footage");
        let seed = options
            .seed
            .filter(|&s| s > 0)
            .unwrap_or_else(|| (rand::random::<u32>() as i64 % 2_000_000_000) + 1);

        let body = json!({
            "model": base_model,
            "prompt": eff_prompt,
            "width": bw,
            "height": bh,
            "frames": frames,
            "seed": seed,
            "steps": eff_steps,
            "cfg": 1.0,
            "sampler": "euler",
            "preview": "auto",
            "pix_fmt": "yuv420p",
            "audio": "generate",
            "options": [
                format!("canvas={}", copied_src.to_string_lossy()),
                format!("lora={adapter}:1.00:fold"),
                format!("latent-upscaler={upsampler_file}:denoise={eff_denoise:.2}:steps={eff_steps}")
            ]
        });

        let _gpu_guard = controller.acquire_gpu("TaoMate-RefVSR 引导超分").await;
        let res = submit_quick_video_job(
            app,
            paths,
            media_server,
            supervisor,
            controller,
            cfg,
            "upscale",
            &format!("RefVSR 引导超清 · {file_label}"),
            &body,
            src_rel,
            Some(seed),
            Some("upscale:taomate_refvsr".into()),
            Some(upsampler_file),
            "RefVSR 引导超清",
            QuickHistoryCtx {
                task_kind: "upscale".into(),
                aspect_ratio: None,
                ref_mode: None,
                first_frame_rel: None,
                last_frame_rel: None,
                ref_image_rels: Vec::new(),
                ref_video_rels: Vec::new(),
                ref_audio_rels: Vec::new(),
                upscaler: Some("taomate_refvsr".into()),
                turbo_engine: None,
                latent_upscale: None,
                codec_opsd: None,
                upscale_prompt: user_prompt.map(str::to_string),
                upscale_denoise: Some(eff_denoise),
                history_source: history_source.into(),
            },
        )
        .await;
        if res.is_err() {
            let _ = fs::remove_file(&copied_src);
        }
        return res;
    }

    // 分支 C：标准像素视频超清放大（RelayVSR 2x/4x / SeedVR2 3B/7B，支持完整细节/倍率/色彩校正/分块/时序批次参数）
    let body = json!({
        "videos": [copied_src.to_string_lossy().to_string()],
        "options": [format!("upscaler={up_spec}")],
        "pix_fmt": "yuv420p"
    });

    let _gpu_guard = controller
        .acquire_gpu(format!("快速 {scale_label} 超清放大"))
        .await;
    let res = submit_quick_video_job(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        "upscale",
        &format!("{scale_label} 超清 · {file_label}"),
        &body,
        src_rel,
        options.seed.filter(|&s| s > 0),
        Some(format!("upscale:{up_spec}")),
        Some(up_base),
        &format!("{scale_label} 超清增强"),
        QuickHistoryCtx {
            task_kind: "upscale".into(),
            aspect_ratio: None,
            ref_mode: None,
            first_frame_rel: None,
            last_frame_rel: None,
            ref_image_rels: Vec::new(),
            ref_video_rels: Vec::new(),
            ref_audio_rels: Vec::new(),
            upscaler: Some(up_spec),
            turbo_engine: None,
            latent_upscale: None,
            codec_opsd: None,
            upscale_prompt: None,
            upscale_denoise: None,
            history_source: history_source.into(),
        },
    )
    .await;
    if res.is_err() {
        let _ = fs::remove_file(&copied_src);
    }
    res
}

#[allow(clippy::too_many_arguments)]
async fn submit_quick_video_job(
    app: &AppEventSink,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    kind: &str,
    prompt_label: &str,
    body: &Value,
    source_rel_path: Option<String>,
    seed: Option<i64>,
    preset: Option<String>,
    model_name: Option<String>,
    shot_title: &str,
    hctx: QuickHistoryCtx,
) -> AppResult<QuickOutputItem> {
    let submitted_at = now_ms();
    let wall_timer = Instant::now();

    let record_failure = |status_str: &str, err_msg: Option<String>, exec_path: &str| {
        let _ = history::record_generation(
            Some(app),
            paths,
            GenerationRecord {
                id: history::new_record_id(),
                source: hctx.history_source.clone(),
                source_label: history::source_label_for(&hctx.history_source).into(),
                media_kind: "video".into(),
                task_kind: hctx.task_kind.clone(),
                task_label: history::task_label_for(&hctx.task_kind).into(),
                status: status_str.into(),
                submitted_at,
                finished_at: now_ms(),
                duration_ms: wall_timer.elapsed().as_millis() as i64,
                project_id: None,
                project_title: None,
                shot_id: None,
                shot_title: None,
                take_id: None,
                quick_item_id: None,
                prompt: prompt_label.to_string(),
                negative_prompt: body
                    .get("prompt_neg")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                model: model_name.clone(),
                preset: preset.clone(),
                aspect_ratio: hctx.aspect_ratio.clone(),
                width: body.get("width").and_then(|v| v.as_u64()).map(|n| n as u32),
                height: body.get("height").and_then(|v| v.as_u64()).map(|n| n as u32),
                media_duration_sec: None,
                fps: Some(24),
                frames: body.get("frames").and_then(|v| v.as_u64()).map(|n| n as u32),
                steps: body.get("steps").and_then(|v| v.as_u64()).map(|n| n as u32),
                cfg: body.get("cfg").and_then(|v| v.as_f64()),
                sampler: body
                    .get("sampler")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                seed,
                audio_mode: body
                    .get("audio")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                upscaler: hctx.upscaler.clone(),
                ref_mode: hctx.ref_mode.clone(),
                first_frame_rel: hctx.first_frame_rel.clone(),
                last_frame_rel: hctx.last_frame_rel.clone(),
                ref_image_rels: hctx.ref_image_rels.clone(),
                ref_video_rels: hctx.ref_video_rels.clone(),
                ref_audio_rels: hctx.ref_audio_rels.clone(),
                source_rel_path: source_rel_path.clone(),
                output_rel_path: None,
                output_abs_path: None,
                thumb_rel_path: None,
                file_size_bytes: None,
                execution_path: Some(exec_path.into()),
                error: err_msg,
                extra_params: json!({
                    "vramBudget": cfg.vram_budget,
                    "quantProfile": cfg.quant_profile,
                    "turboEngine": hctx.turbo_engine,
                    "latentUpscale": hctx.latent_upscale,
                    "codecOpsd": hctx.codec_opsd,
                    "upscaler": hctx.upscaler,
                    "upscalePrompt": hctx.upscale_prompt,
                    "upscaleDenoise": hctx.upscale_denoise,
                    "options": body.get("options").cloned().unwrap_or(Value::Null),
                }),
            },
        );
    };

    let http = supervisor.http();
    let mut use_cli_fallback = requires_cli_render(body);
    let mut job_id = format!("cli_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let mut final_wall_ms: Option<f64> = None;
    let mut port: u16 = 0;
    let mut api_key = String::new();

    if !use_cli_fallback {
        let (p, k) = supervisor.ensure_started(cfg).await?;
        port = p;
        api_key = k;
        let payload_bytes = serde_json::to_vec(body)?;
        let submit_url = format!("http://127.0.0.1:{port}/v1/videos");

        let resp = http
            .post(&submit_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("Content-Type", "application/json")
            .header("Content-Length", payload_bytes.len().to_string())
            .body(payload_bytes)
            .send()
            .await?;
        let st = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        if !st.is_success() {
            if is_http_option_disallowed(&txt) {
                use_cli_fallback = true;
            } else {
                let friendly = extract_tela_error(&txt);
                record_failure("failed", Some(friendly.clone()), "serve");
                let _ = app.emit(
                    "tela://job-progress",
                    JobProgressEvent {
                        job_id: String::new(),
                        project_id: "quick_lab".into(),
                        shot_id: "quick_lab".into(),
                        shot_title: shot_title.into(),
                        status: "failed".into(),
                        progress: 0,
                        phase_label: "提交失败".into(),
                        elapsed_s: 0.0,
                        preview_url: None,
                        preview_seq: 0,
                        error: Some(friendly.clone()),
                    },
                );
                return Err(AppError::msg(friendly));
            }
        } else {
            let created: Value = serde_json::from_str(&txt)?;
            job_id = created
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AppError::msg("引擎未返回任务 ID"))?
                .to_string();
            controller.set_active_job(Some(job_id.clone())).await;

            let _ = app.emit(
                "tela://job-progress",
                JobProgressEvent {
                    job_id: job_id.clone(),
                    project_id: "quick_lab".into(),
                    shot_id: "quick_lab".into(),
                    shot_title: shot_title.into(),
                    status: "queued".into(),
                    progress: 1,
                    phase_label: "已进入队列，正在准备权重…".into(),
                    elapsed_s: 0.0,
                    preview_url: None,
                    preview_seq: 0,
                    error: None,
                },
            );
        }
    }

    let preview_file = paths.live_preview_dir.join(format!("{job_id}.png"));
    let mut last_preview_seq = 0u64;
    if !use_cli_fallback {
        let status_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
        let preview_endpoint = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/preview");
        let preview_rel = format!("data/live_preview/{job_id}.png");

        loop {
            tokio::time::sleep(Duration::from_millis(650)).await;
            if controller.is_cancelled() {
                let del_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
                let _ = http
                    .delete(&del_url)
                    .header("Authorization", format!("Bearer {api_key}"))
                    .send()
                    .await;
                let _ = tokio::fs::remove_file(&preview_file).await;
                controller.set_active_job(None).await;
                record_failure("cancelled", None, "serve");
                let _ = app.emit(
                    "tela://job-progress",
                    JobProgressEvent {
                        job_id,
                        project_id: "quick_lab".into(),
                        shot_id: "quick_lab".into(),
                        shot_title: shot_title.into(),
                        status: "cancelled".into(),
                        progress: 0,
                        phase_label: "已停止生成".into(),
                        elapsed_s: 0.0,
                        preview_url: None,
                        preview_seq: last_preview_seq,
                        error: None,
                    },
                );
                return Err(AppError::msg("已取消当前生成任务"));
            }

            let poll = http
                .get(&status_url)
                .header("Authorization", format!("Bearer {api_key}"))
                .send()
                .await?;
            if !poll.status().is_success() {
                let _ = tokio::fs::remove_file(&preview_file).await;
                controller.set_active_job(None).await;
                return Err(AppError::msg("查询生成进度失败，请检查引擎状态"));
            }
            let info: Value = poll.json().await?;
            let state = info.get("status").and_then(|v| v.as_str()).unwrap_or("in_progress");
            let progress = info.get("progress").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let elapsed_s = info.get("elapsed_s").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let preview_avail = info.get("preview_available").and_then(|v| v.as_bool()).unwrap_or(false);
            let preview_seq = info.get("preview_seq").and_then(|v| v.as_u64()).unwrap_or(0);

            let mut preview_url = None;
            if preview_avail && preview_seq > last_preview_seq && state == "in_progress" {
                if let Ok(pr) = http
                    .get(&preview_endpoint)
                    .header("Authorization", format!("Bearer {api_key}"))
                    .send()
                    .await
                {
                    if pr.status().is_success() {
                        if let Ok(bytes) = pr.bytes().await {
                            if tokio::fs::write(&preview_file, &bytes).await.is_ok() {
                                last_preview_seq = preview_seq;
                                preview_url = Some(format!(
                                    "{}&seq={}",
                                    media_server.media_url(&preview_rel),
                                    preview_seq
                                ));
                            }
                        }
                    }
                }
            } else if last_preview_seq > 0 && state == "in_progress" {
                preview_url = Some(format!(
                    "{}&seq={}",
                    media_server.media_url(&preview_rel),
                    last_preview_seq
                ));
            }

            if state == "failed" {
                let err_msg = info
                    .pointer("/error/message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("生成失败")
                    .to_string();
                let _ = tokio::fs::remove_file(&preview_file).await;
                let del_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
                let _ = http
                    .delete(&del_url)
                    .header("Authorization", format!("Bearer {api_key}"))
                    .send()
                    .await;

                if is_ledger_gate_bug(&err_msg) || is_vram_oom_error(&err_msg) {
                    use_cli_fallback = true;
                    final_wall_ms = None;
                    break;
                }

                let friendly = translate_common_error(&err_msg);
                controller.set_active_job(None).await;
                record_failure("failed", Some(friendly.clone()), "serve");
                let _ = app.emit(
                    "tela://job-progress",
                    JobProgressEvent {
                        job_id,
                        project_id: "quick_lab".into(),
                        shot_id: "quick_lab".into(),
                        shot_title: shot_title.into(),
                        status: "failed".into(),
                        progress,
                        phase_label: "生成失败".into(),
                        elapsed_s,
                        preview_url: None,
                        preview_seq: last_preview_seq,
                        error: Some(friendly.clone()),
                    },
                );
                return Err(AppError::msg(friendly));
            }

            if state == "completed" {
                final_wall_ms = info.pointer("/tela/wall_ms").and_then(|v| v.as_f64());
                break;
            }

            let _ = app.emit(
                "tela://job-progress",
                JobProgressEvent {
                    job_id: job_id.clone(),
                    project_id: "quick_lab".into(),
                    shot_id: "quick_lab".into(),
                    shot_title: shot_title.into(),
                    status: state.into(),
                    progress,
                    phase_label: if state == "queued" {
                        "队列准备中…".into()
                    } else {
                        format!("推理生成中 ({progress}%)")
                    },
                    elapsed_s,
                    preview_url,
                    preview_seq: last_preview_seq,
                    error: None,
                },
            );
        }
    }

    let _ = tokio::fs::remove_file(&preview_file).await;
    let item_id = format!("qk_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let vid_dir = quick_dir(paths).join("videos");
    let thumb_dir = quick_dir(paths).join("thumbs");
    tokio::fs::create_dir_all(&vid_dir).await?;
    tokio::fs::create_dir_all(&thumb_dir).await?;

    let out_mp4 = vid_dir.join(format!("{item_id}.mp4"));
    let resolved_wall_ms = if use_cli_fallback {
        match run_tela_cli_render(
            Some(app),
            paths,
            supervisor,
            Some(controller),
            cfg,
            body,
            &out_mp4,
            false,
            &job_id,
            "quick_lab",
            "quick_lab",
            shot_title,
        )
        .await
        {
            Ok(wall_ms) => {
                controller.set_active_job(None).await;
                Some(wall_ms)
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&out_mp4).await;
                controller.set_active_job(None).await;
                let msg = err.to_string();
                let is_cancel = msg.contains("已取消");
                record_failure(
                    if is_cancel { "cancelled" } else { "failed" },
                    if is_cancel { None } else { Some(msg.clone()) },
                    "cli_fallback",
                );
                let _ = app.emit(
                    "tela://job-progress",
                    JobProgressEvent {
                        job_id,
                        project_id: "quick_lab".into(),
                        shot_id: "quick_lab".into(),
                        shot_title: shot_title.into(),
                        status: if is_cancel { "cancelled" } else { "failed" }.into(),
                        progress: 0,
                        phase_label: if is_cancel { "已停止生成" } else { "生成失败" }.into(),
                        elapsed_s: 0.0,
                        preview_url: None,
                        preview_seq: 0,
                        error: if is_cancel { None } else { Some(msg.clone()) },
                    },
                );
                return Err(err);
            }
        }
    } else {
        let content_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/content");
        let dl = http
            .get(&content_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await?;
        if !dl.status().is_success() {
            controller.set_active_job(None).await;
            return Err(AppError::msg("下载生成视频失败"));
        }
        let mut file = tokio::fs::File::create(&out_mp4).await?;
        let mut stream = dl.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let data = chunk?;
            file.write_all(&data).await?;
        }
        file.flush().await?;
        drop(file);

        let del_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
        let _ = http
            .delete(&del_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await;
        controller.set_active_job(None).await;
        final_wall_ms
    };

    let probed = ffmpeg::probe_video(paths, &out_mp4).await.ok();
    let thumb_abs = thumb_dir.join(format!("{item_id}.jpg"));
    let thumb_rel = if ffmpeg::generate_thumbnail(paths, &out_mp4, &thumb_abs)
        .await
        .is_ok()
    {
        paths.to_rel_path(&thumb_abs)
    } else {
        None
    };

    let rel_path = paths
        .to_rel_path(&out_mp4)
        .ok_or_else(|| AppError::msg("计算输出路径失败"))?;

    let item = push_history_item(
        paths,
        QuickOutputItem {
            id: item_id.clone(),
            kind: kind.to_string(),
            prompt: prompt_label.to_string(),
            rel_path: rel_path.clone(),
            thumb_rel_path: thumb_rel.clone(),
            source_rel_path: source_rel_path.clone(),
            width: probed.as_ref().map(|p| p.width),
            height: probed.as_ref().map(|p| p.height),
            duration_sec: probed.as_ref().map(|p| p.duration_sec),
            preset: preset.clone(),
            model: model_name.clone(),
            seed,
            wall_ms: resolved_wall_ms,
            created_at: now_ms(),
        },
    )?;

    let duration_ms = resolved_wall_ms
        .map(|w| w.round().max(0.0) as i64)
        .filter(|&d| d > 0)
        .unwrap_or_else(|| wall_timer.elapsed().as_millis() as i64);
    let _ = history::record_generation(
        Some(app),
        paths,
        GenerationRecord {
            id: history::new_record_id(),
            source: hctx.history_source.clone(),
            source_label: history::source_label_for(&hctx.history_source).into(),
            media_kind: "video".into(),
            task_kind: hctx.task_kind.clone(),
            task_label: history::task_label_for(&hctx.task_kind).into(),
            status: "succeeded".into(),
            submitted_at,
            finished_at: now_ms(),
            duration_ms,
            project_id: None,
            project_title: None,
            shot_id: None,
            shot_title: None,
            take_id: None,
            quick_item_id: Some(item_id),
            prompt: prompt_label.to_string(),
            negative_prompt: body
                .get("prompt_neg")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            model: model_name,
            preset,
            aspect_ratio: hctx.aspect_ratio,
            width: probed
                .as_ref()
                .map(|p| p.width)
                .or_else(|| body.get("width").and_then(|v| v.as_u64()).map(|n| n as u32)),
            height: probed
                .as_ref()
                .map(|p| p.height)
                .or_else(|| body.get("height").and_then(|v| v.as_u64()).map(|n| n as u32)),
            media_duration_sec: probed.as_ref().map(|p| p.duration_sec),
            fps: Some(24),
            frames: body.get("frames").and_then(|v| v.as_u64()).map(|n| n as u32),
            steps: body.get("steps").and_then(|v| v.as_u64()).map(|n| n as u32),
            cfg: body.get("cfg").and_then(|v| v.as_f64()),
            sampler: body
                .get("sampler")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            seed,
            audio_mode: body
                .get("audio")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            upscaler: hctx.upscaler.clone(),
            ref_mode: hctx.ref_mode,
            first_frame_rel: hctx.first_frame_rel,
            last_frame_rel: hctx.last_frame_rel,
            ref_image_rels: hctx.ref_image_rels,
            ref_video_rels: hctx.ref_video_rels,
            ref_audio_rels: hctx.ref_audio_rels,
            source_rel_path,
            output_rel_path: Some(rel_path),
            output_abs_path: None,
            thumb_rel_path: thumb_rel,
            file_size_bytes: history::file_size_of_path(&out_mp4),
            execution_path: Some(if use_cli_fallback { "cli_fallback" } else { "serve" }.into()),
            error: None,
            extra_params: json!({
                "vramBudget": cfg.vram_budget,
                "quantProfile": cfg.quant_profile,
                "turboEngine": hctx.turbo_engine,
                "latentUpscale": hctx.latent_upscale,
                "codecOpsd": hctx.codec_opsd,
                "upscaler": hctx.upscaler,
                "upscalePrompt": hctx.upscale_prompt,
                "upscaleDenoise": hctx.upscale_denoise,
                "options": body.get("options").cloned().unwrap_or(Value::Null),
            }),
        },
    );

    let _ = app.emit(
        "tela://job-progress",
        JobProgressEvent {
            job_id,
            project_id: "quick_lab".into(),
            shot_id: "quick_lab".into(),
            shot_title: shot_title.into(),
            status: "completed".into(),
            progress: 100,
            phase_label: "生成完成".into(),
            elapsed_s: resolved_wall_ms.unwrap_or(0.0) / 1000.0,
            preview_url: None,
            preview_seq: last_preview_seq,
            error: None,
        },
    );

    Ok(item)
}

pub async fn run_quick_image(
    app: &AppEventSink,
    paths: &AppPaths,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    req: QuickImageRequest,
) -> AppResult<QuickOutputItem> {
    run_quick_image_with_source(app, paths, supervisor, controller, cfg, req, "quick_lab").await
}

pub async fn run_quick_image_with_source(
    app: &AppEventSink,
    paths: &AppPaths,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    req: QuickImageRequest,
    history_source: &str,
) -> AppResult<QuickOutputItem> {
    if req.prompt.trim().is_empty() {
        return Err(AppError::msg("请输入图像描述提示词"));
    }
    let submitted_at = now_ms();
    let inv = scan_model_inventory(paths, cfg);
    let is_edit = req.mode == "edit"
        && req
            .source_image_path
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
    if req.mode == "edit" && !is_edit {
        return Err(AppError::msg("请先选择需要修改的原图"));
    }
    let selected_model = resolve_image_model(&inv, req.model.as_deref(), is_edit)
        .ok_or_else(|| AppError::msg("未找到可用的生图/视频主模型，请先在「模型中心」安装核心权重"))?;

    let is_h3_image = selected_model.to_ascii_lowercase().contains("h3_image")
        || selected_model.to_ascii_lowercase().contains("h3-image");
    let mp_cap = if is_h3_image { 16.0 } else { 4.0 };
    let effective_mp = req.megapixels.clamp(0.5, mp_cap);
    let (w, h) = compute_image_dimensions(&req.aspect_ratio, effective_mp, 1024, 1024);

    let mut source_rel_path: Option<String> = None;
    let mut copied_src_abs: Option<PathBuf> = None;
    let mut extra_ref_abs: Vec<String> = Vec::new();
    let mut extra_ref_rels: Vec<String> = Vec::new();
    let mut options: Vec<String> = vec!["lora=none".to_string()];
    let mut body = json!({
        "model": selected_model,
        "prompt": req.prompt.trim(),
        "size": format!("{w}x{h}"),
        "response_format": "url",
        "output_format": "png",
    });
    let obj = body.as_object_mut().unwrap();
    if let Some(s) = req.seed.filter(|&x| x > 0) {
        obj.insert("seed".into(), json!(s));
    }

    if selected_model.to_ascii_lowercase().contains("ideogram") {
        obj.insert("steps".into(), json!(12));
        obj.insert("sampler".into(), json!("euler"));
    }
    if is_edit {
        if let Some(src_str) = req.source_image_path.as_deref() {
            let src_abs = resolve_input_path(paths, src_str)?;
            obj.insert("image".into(), json!(src_abs.to_string_lossy().to_string()));
            // 拷贝源图供 A/B 卷帘对比（失败时回收，避免残留孤立文件）
            let src_dir = quick_dir(paths).join("sources");
            fs::create_dir_all(&src_dir)?;
            let uid = &Uuid::new_v4().simple().to_string()[..10];
            let ext = src_abs.extension().and_then(|s| s.to_str()).unwrap_or("png");
            let dst = src_dir.join(format!("img_src_{uid}.{ext}"));
            if fs::copy(&src_abs, &dst).is_ok() {
                source_rel_path = paths.to_rel_path(&dst);
                copied_src_abs = Some(dst);
            }
        }
        // snapback 仅 Ideogram 4.6 支持，H3 系列模型不发送该选项以免报错
        if selected_model.to_ascii_lowercase().contains("ideogram") {
            if let Some(snap) = req.snapback {
                options.push(format!("snapback={}", if snap { "on" } else { "off" }));
            }
        }
    }
    for rp in req
        .ref_image_paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(6)
    {
        if req.source_image_path.as_deref().map(str::trim) == Some(rp) {
            continue;
        }
        let abs = resolve_input_path(paths, rp)?;
        let staged = stage_quick_input(paths, rp).ok().or_else(|| paths.to_rel_path(&abs));
        if let Some(rel) = staged {
            extra_ref_rels.push(rel);
        }
        extra_ref_abs.push(abs.to_string_lossy().to_string());
    }
    if !extra_ref_abs.is_empty() {
        obj.insert("refs".into(), json!(extra_ref_abs));
    }
    obj.insert("options".into(), json!(options));

    let _gpu_guard = controller
        .acquire_gpu(if is_edit { "快速创作修图" } else { "快速创作出图" })
        .await;
    let (port, api_key) = supervisor.ensure_started(cfg).await?;
    let http = supervisor.http();
    let endpoint = if is_edit {
        format!("http://127.0.0.1:{port}/v1/images/edits")
    } else {
        format!("http://127.0.0.1:{port}/v1/images/generations")
    };

    let item_id = format!("qi_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let shot_title = if is_edit { "快速创作修图" } else { "快速创作出图" };
    let task_kind = if is_edit { "i2i" } else { "t2i" };
    let _ = app.emit(
        "tela://job-progress",
        JobProgressEvent {
            job_id: item_id.clone(),
            project_id: "quick_lab".into(),
            shot_id: "quick_lab".into(),
            shot_title: shot_title.into(),
            status: "in_progress".into(),
            progress: 12,
            phase_label: if is_edit {
                "正在参考原图精修生成…".into()
            } else {
                format!("正在生成 {w}×{h} 高清静帧…")
            },
            elapsed_s: 0.0,
            preview_url: None,
            preview_seq: 0,
            error: None,
        },
    );

    let started = Instant::now();
    let payload_bytes = serde_json::to_vec(&body)?;
    let resp = match http
        .post(&endpoint)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .header("Content-Length", payload_bytes.len().to_string())
        .body(payload_bytes)
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            if let Some(p) = &copied_src_abs {
                let _ = fs::remove_file(p);
            }
            let msg = format!("连接本地推理引擎失败: {err}");
            let _ = history::record_generation(
                Some(app),
                paths,
                GenerationRecord {
                    id: history::new_record_id(),
                    source: history_source.into(),
                    source_label: history::source_label_for(history_source).into(),
                    media_kind: "image".into(),
                    task_kind: task_kind.into(),
                    task_label: history::task_label_for(task_kind).into(),
                    status: "failed".into(),
                    submitted_at,
                    finished_at: now_ms(),
                    duration_ms: started.elapsed().as_millis() as i64,
                    project_id: None,
                    project_title: None,
                    shot_id: None,
                    shot_title: None,
                    take_id: None,
                    quick_item_id: None,
                    prompt: req.prompt.trim().to_string(),
                    negative_prompt: None,
                    model: Some(selected_model),
                    preset: Some(req.mode),
                    aspect_ratio: Some(req.aspect_ratio),
                    width: Some(w),
                    height: Some(h),
                    media_duration_sec: None,
                    fps: None,
                    frames: Some(1),
                    steps: None,
                    cfg: None,
                    sampler: None,
                    seed: req.seed,
                    audio_mode: None,
                    upscaler: None,
                    ref_mode: if is_edit { Some("edit".into()) } else { None },
                    first_frame_rel: None,
                    last_frame_rel: None,
                    ref_image_rels: Vec::new(),
                    ref_video_rels: Vec::new(),
                    ref_audio_rels: Vec::new(),
                    source_rel_path: None,
                    output_rel_path: None,
                    output_abs_path: None,
                    thumb_rel_path: None,
                    file_size_bytes: None,
                    execution_path: Some("serve".into()),
                    error: Some(msg.clone()),
                    extra_params: json!({ "megapixels": req.megapixels, "vramBudget": cfg.vram_budget }),
                },
            );
            let _ = app.emit(
                "tela://job-progress",
                JobProgressEvent {
                    job_id: item_id,
                    project_id: "quick_lab".into(),
                    shot_id: "quick_lab".into(),
                    shot_title: shot_title.into(),
                    status: "failed".into(),
                    progress: 0,
                    phase_label: "生成失败".into(),
                    elapsed_s: started.elapsed().as_secs_f64(),
                    preview_url: None,
                    preview_seq: 0,
                    error: Some(msg.clone()),
                },
            );
            return Err(AppError::msg(msg));
        }
    };
    let st = resp.status();
    let txt = resp.text().await.unwrap_or_default();

    let img_dir = quick_dir(paths).join("images");
    tokio::fs::create_dir_all(&img_dir).await?;
    let out_png = img_dir.join(format!("{item_id}.png"));

    let used_fallback = !st.is_success() && (is_ledger_gate_bug(&txt) || is_vram_oom_error(&txt));
    let used_model = if used_fallback {
        if let Err(err) = run_tela_cli_render(
            Some(app),
            paths,
            supervisor,
            Some(controller),
            cfg,
            &body,
            &out_png,
            true,
            &item_id,
            "quick_lab",
            "quick_lab",
            shot_title,
        )
        .await
        {
            let _ = tokio::fs::remove_file(&out_png).await;
            if let Some(p) = &copied_src_abs {
                let _ = fs::remove_file(p);
            }
            let msg = err.to_string();
            let is_cancel = msg.contains("已取消");
            let _ = history::record_generation(
                Some(app),
                paths,
                GenerationRecord {
                    id: history::new_record_id(),
                    source: history_source.into(),
                    source_label: history::source_label_for(history_source).into(),
                    media_kind: "image".into(),
                    task_kind: task_kind.into(),
                    task_label: history::task_label_for(task_kind).into(),
                    status: if is_cancel { "cancelled" } else { "failed" }.into(),
                    submitted_at,
                    finished_at: now_ms(),
                    duration_ms: started.elapsed().as_millis() as i64,
                    project_id: None,
                    project_title: None,
                    shot_id: None,
                    shot_title: None,
                    take_id: None,
                    quick_item_id: None,
                    prompt: req.prompt.trim().to_string(),
                    negative_prompt: None,
                    model: Some(selected_model),
                    preset: Some(req.mode),
                    aspect_ratio: Some(req.aspect_ratio),
                    width: Some(w),
                    height: Some(h),
                    media_duration_sec: None,
                    fps: None,
                    frames: Some(1),
                    steps: None,
                    cfg: None,
                    sampler: None,
                    seed: req.seed,
                    audio_mode: None,
                    upscaler: None,
                    ref_mode: if is_edit { Some("edit".into()) } else { None },
                    first_frame_rel: None,
                    last_frame_rel: None,
                    ref_image_rels: Vec::new(),
                    ref_video_rels: Vec::new(),
                    ref_audio_rels: Vec::new(),
                    source_rel_path: None,
                    output_rel_path: None,
                    output_abs_path: None,
                    thumb_rel_path: None,
                    file_size_bytes: None,
                    execution_path: Some("cli_fallback".into()),
                    error: if is_cancel { None } else { Some(msg.clone()) },
                    extra_params: json!({ "megapixels": req.megapixels, "vramBudget": cfg.vram_budget }),
                },
            );
            let _ = app.emit(
                "tela://job-progress",
                JobProgressEvent {
                    job_id: item_id,
                    project_id: "quick_lab".into(),
                    shot_id: "quick_lab".into(),
                    shot_title: shot_title.into(),
                    status: if is_cancel { "cancelled" } else { "failed" }.into(),
                    progress: 0,
                    phase_label: if is_cancel { "已停止生成" } else { "生成失败" }.into(),
                    elapsed_s: started.elapsed().as_secs_f64(),
                    preview_url: None,
                    preview_seq: 0,
                    error: if is_cancel { None } else { Some(msg) },
                },
            );
            return Err(err);
        }
        Some(selected_model.clone())
    } else if !st.is_success() {
        if let Some(p) = &copied_src_abs {
            let _ = fs::remove_file(p);
        }
        let friendly = extract_tela_error(&txt);
        let _ = history::record_generation(
            Some(app),
            paths,
            GenerationRecord {
                id: history::new_record_id(),
                source: history_source.into(),
                source_label: history::source_label_for(history_source).into(),
                media_kind: "image".into(),
                task_kind: task_kind.into(),
                task_label: history::task_label_for(task_kind).into(),
                status: "failed".into(),
                submitted_at,
                finished_at: now_ms(),
                duration_ms: started.elapsed().as_millis() as i64,
                project_id: None,
                project_title: None,
                shot_id: None,
                shot_title: None,
                take_id: None,
                quick_item_id: None,
                prompt: req.prompt.trim().to_string(),
                negative_prompt: None,
                model: Some(selected_model),
                preset: Some(req.mode),
                aspect_ratio: Some(req.aspect_ratio),
                width: Some(w),
                height: Some(h),
                media_duration_sec: None,
                fps: None,
                frames: Some(1),
                steps: None,
                cfg: None,
                sampler: None,
                seed: req.seed,
                audio_mode: None,
                upscaler: None,
                ref_mode: if is_edit { Some("edit".into()) } else { None },
                first_frame_rel: None,
                last_frame_rel: None,
                ref_image_rels: Vec::new(),
                ref_video_rels: Vec::new(),
                ref_audio_rels: Vec::new(),
                source_rel_path: None,
                output_rel_path: None,
                output_abs_path: None,
                thumb_rel_path: None,
                file_size_bytes: None,
                execution_path: Some("serve".into()),
                error: Some(friendly.clone()),
                extra_params: json!({ "megapixels": req.megapixels, "vramBudget": cfg.vram_budget }),
            },
        );
        let _ = app.emit(
            "tela://job-progress",
            JobProgressEvent {
                job_id: item_id,
                project_id: "quick_lab".into(),
                shot_id: "quick_lab".into(),
                shot_title: shot_title.into(),
                status: "failed".into(),
                progress: 0,
                phase_label: "生成失败".into(),
                elapsed_s: started.elapsed().as_secs_f64(),
                preview_url: None,
                preview_seq: 0,
                error: Some(friendly.clone()),
            },
        );
        return Err(AppError::msg(friendly));
    } else {
        let val: Value = serde_json::from_str(&txt)?;
        let img_url = val
            .pointer("/data/0/url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::msg("引擎未返回生成图像地址"))?;
        let used_model = val
            .get("model")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| Some(selected_model.clone()));

        let img_resp = http
            .get(img_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await?;
        if !img_resp.status().is_success() {
            if let Some(p) = &copied_src_abs {
                let _ = fs::remove_file(p);
            }
            return Err(AppError::msg(format!(
                "获取生成图像数据失败 (HTTP {})",
                img_resp.status().as_u16()
            )));
        }
        let png_bytes = img_resp.bytes().await?;
        tokio::fs::write(&out_png, &png_bytes).await?;
        used_model
    };

    let rel_path = paths
        .to_rel_path(&out_png)
        .ok_or_else(|| AppError::msg("计算图像路径失败"))?;

    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
    let item = push_history_item(
        paths,
        QuickOutputItem {
            id: item_id.clone(),
            kind: "image".into(),
            prompt: req.prompt.trim().to_string(),
            rel_path: rel_path.clone(),
            thumb_rel_path: None,
            source_rel_path: source_rel_path.clone(),
            width: Some(w),
            height: Some(h),
            duration_sec: None,
            preset: Some(req.mode.clone()),
            model: used_model.clone(),
            seed: req.seed,
            wall_ms: Some(wall_ms),
            created_at: now_ms(),
        },
    )?;

    let _ = history::record_generation(
        Some(app),
        paths,
        GenerationRecord {
            id: history::new_record_id(),
            source: history_source.into(),
            source_label: history::source_label_for(history_source).into(),
            media_kind: "image".into(),
            task_kind: task_kind.into(),
            task_label: history::task_label_for(task_kind).into(),
            status: "succeeded".into(),
            submitted_at,
            finished_at: now_ms(),
            duration_ms: wall_ms.round().max(0.0) as i64,
            project_id: None,
            project_title: None,
            shot_id: None,
            shot_title: None,
            take_id: None,
            quick_item_id: Some(item_id.clone()),
            prompt: req.prompt.trim().to_string(),
            negative_prompt: None,
            model: used_model,
            preset: Some(req.mode),
            aspect_ratio: Some(req.aspect_ratio),
            width: Some(w),
            height: Some(h),
            media_duration_sec: None,
            fps: None,
            frames: Some(1),
            steps: None,
            cfg: None,
            sampler: None,
            seed: req.seed,
            audio_mode: None,
            upscaler: None,
            ref_mode: if is_edit { Some("edit".into()) } else { None },
            first_frame_rel: None,
            last_frame_rel: None,
            ref_image_rels: extra_ref_rels,
            ref_video_rels: Vec::new(),
            ref_audio_rels: Vec::new(),
            source_rel_path,
            output_rel_path: Some(rel_path),
            output_abs_path: None,
            thumb_rel_path: None,
            file_size_bytes: history::file_size_of_path(&out_png),
            execution_path: Some(if used_fallback { "cli_fallback" } else { "serve" }.into()),
            error: None,
            extra_params: json!({
                "megapixels": effective_mp,
                "imageModel": req.model,
                "snapback": req.snapback,
                "vramBudget": cfg.vram_budget,
                "quantProfile": cfg.quant_profile,
            }),
        },
    );

    let _ = app.emit(
        "tela://job-progress",
        JobProgressEvent {
            job_id: item_id,
            project_id: "quick_lab".into(),
            shot_id: "quick_lab".into(),
            shot_title: shot_title.into(),
            status: "completed".into(),
            progress: 100,
            phase_label: "生成完成".into(),
            elapsed_s: wall_ms / 1000.0,
            preview_url: None,
            preview_seq: 0,
            error: None,
        },
    );

    Ok(item)
}

/// 一键将快速创作结果转为正式导演项目，无缝衔接多镜精剪与续拍
pub fn promote_to_project(paths: &AppPaths, item_id: &str) -> AppResult<DirectorProject> {
    let items = list_history(paths)?;
    let item = items
        .into_iter()
        .find(|x| x.id == item_id)
        .ok_or_else(|| AppError::msg("未找到对应的快速创作记录"))?;

    let src_abs = paths.resolve_safe_rel_path(&item.rel_path)?;
    if !src_abs.is_file() {
        return Err(AppError::msg("源文件已不存在"));
    }

    let title_snippet: String = item.prompt.chars().take(16).collect();
    let title = if title_snippet.trim().is_empty() {
        "来自快速创作的项目".to_string()
    } else {
        title_snippet.trim().to_string()
    };

    let aspect = match (item.width, item.height) {
        (Some(w), Some(h)) if h > w => "9:16",
        (Some(w), Some(h)) if w == h => "1:1",
        _ => "16:9",
    };

    let mut proj = store::create_project(paths, Some(title), Some("blank"), Some(aspect))?;

    if item.kind == "image" || is_image_rel_path(&item.rel_path) {
        let (rel_asset, orig_name) =
            store::import_file_into_project(paths, &proj.id, Path::new(&src_abs), "assets")?;
        proj.shared.images.push(DirectorAsset {
            id: format!("asset_{}", &Uuid::new_v4().simple().to_string()[..8]),
            kind: "image".into(),
            slot_index: 0,
            alias: "快速创作图".into(),
            rel_path: rel_asset.clone(),
            original_name: Some(orig_name.clone()),
            thumb_rel_path: None,
        });
        if let Some(shot) = proj.shots.first_mut() {
            shot.mode = "i2v".into();
            shot.prompt = item.prompt.clone();
            shot.start_frame = Some(DirectorMediaRef {
                rel_path: rel_asset,
                original_name: Some(orig_name),
                width: item.width,
                height: item.height,
                duration_sec: None,
            });
        }
    } else {
        let (rel_take, _) =
            store::import_file_into_project(paths, &proj.id, Path::new(&src_abs), "takes")?;
        let thumb_rel = item.thumb_rel_path.as_deref().and_then(|tr| {
            paths
                .resolve_safe_rel_path(tr)
                .ok()
                .and_then(|abs| {
                    store::import_file_into_project(paths, &proj.id, &abs, "thumbs")
                        .ok()
                        .map(|(r, _)| r)
                })
        });
        let take_id = format!("take_{}", &Uuid::new_v4().simple().to_string()[..10]);
        if let Some(shot) = proj.shots.first_mut() {
            shot.prompt = item.prompt.clone();
            shot.duration_sec = item
                .duration_sec
                .unwrap_or(5.0)
                .clamp(1.0, MAX_SHOT_DURATION_SEC);
            shot.takes.push(DirectorShotTake {
                id: take_id.clone(),
                rel_path: rel_take,
                thumb_rel_path: thumb_rel,
                seed: item.seed,
                preset: item.preset,
                model: item.model,
                duration_sec: item.duration_sec,
                width: item.width,
                height: item.height,
                wall_ms: item.wall_ms,
                created_at: item.created_at,
                starred: true,
            });
            shot.active_take_id = Some(take_id);
        }
        // 自动预置第 2 镜并开启续拍，方便用户直接往下接戏
        proj.shots.push(store::make_default_shot(2, "r2v", ""));
    }

    store::save_project(paths, proj)
}

/// 为快捷创作视频按档位、加速引擎与帧数填充采样参数；超过 15 秒（362 帧）自动启用滑窗长镜，
/// 满足 TELA windowed MultiDiffusion 约束（CFG=1.0、零历史采样器、无 spectral/step-cache/dwd-adapter、首尾帧 keyframe-until=0）。
#[allow(clippy::too_many_arguments)]
fn apply_quick_video_preset_options(
    obj: &mut serde_json::Map<String, Value>,
    preset: &str,
    turbo_engine: &str,
    latent_upscale: bool,
    codec_opsd: bool,
    frames: u32,
    is_ref2va: bool,
    is_fasth3: bool,
    use_branch_lora: bool,
    has_keyframes: bool,
    has_ref_videos: bool,
    inv: &ModelInventory,
) -> AppResult<Option<String>> {
    let mut options: Vec<String> = Vec::new();
    let mut active_upscaler: Option<String> = None;
    let mut applied_dwd = false;
    let use_windowing = frames > AUTO_WINDOW_TRIGGER_FRAMES;

    let mut attach_turbo_cfg1 =
        |obj: &mut serde_json::Map<String, Value>, options: &mut Vec<String>, allow_dwd: bool| {
            obj.insert("cfg".into(), json!(1.0));
            if is_fasth3 {
                obj.insert("steps".into(), json!(8));
                obj.insert("sampler".into(), json!("euler"));
                options.push("lora=none".into());
                return;
            }
            if allow_dwd && (turbo_engine == "pih3_4step" || turbo_engine == "pih3_2step") {
                let dwd = if turbo_engine == "pih3_2step" {
                    inv.default_pih3_2step
                        .clone()
                        .or_else(|| inv.default_pih3_4step.clone())
                } else {
                    inv.default_pih3_4step
                        .clone()
                        .or_else(|| inv.default_pih3_2step.clone())
                };
                if let Some(adapter) = dwd {
                    let is_2step = adapter.to_ascii_lowercase().contains("2step");
                    obj.insert("steps".into(), json!(if is_2step { 2 } else { 4 }));
                    obj.insert("sampler".into(), json!("euler"));
                    options.push("lora=none".into());
                    options.push(format!("dwd-adapter={adapter}"));
                    applied_dwd = true;
                    return;
                }
            }
            let turbo = if turbo_engine == "anyflow2" {
                if is_ref2va {
                    inv.default_anyflow2_ref2va
                        .clone()
                        .or_else(|| inv.default_anyflow2_t2va.clone())
                        .or_else(|| inv.default_ref2va_turbo.clone())
                } else {
                    inv.default_anyflow2_t2va
                        .clone()
                        .or_else(|| inv.default_anyflow2_ref2va.clone())
                        .or_else(|| inv.default_fl2va_turbo.clone())
                }
            } else if is_ref2va {
                inv.default_ref2va_turbo.clone()
            } else {
                inv.default_fl2va_turbo.clone()
            };
            if let Some(lora) = turbo {
                let low = lora.to_ascii_lowercase();
                if low.contains("anyflow2") {
                    obj.insert("steps".into(), json!(4));
                    obj.insert("sampler".into(), json!("euler"));
                    options.push("shift=12/3".into());
                    options.push("spark=on".into());
                } else if low.contains("8step") {
                    obj.insert("steps".into(), json!(8));
                    obj.insert("sampler".into(), json!("euler"));
                } else {
                    obj.insert("steps".into(), json!(6));
                    obj.insert("sampler".into(), json!("lcm"));
                }
                let mode = if use_branch_lora { "branch" } else { "fold" };
                options.push(format!("lora={lora}:1.00:{mode}"));
            } else {
                obj.insert("steps".into(), json!(16));
                obj.insert("sampler".into(), json!("euler"));
                options.push("lora=none".into());
            }
        };

    if use_windowing {
        if preset == "master_vsr" {
            let valid_up = validate_upscaler_ready(inv, "relayvsr")?;
            active_upscaler = Some(valid_up.clone());
            options.push(format!("upscaler={valid_up}"));
        }
        attach_turbo_cfg1(obj, &mut options, false);
        options.push(format!("window-frames={DEFAULT_AUTO_WINDOW_FRAMES}"));
        options.push(format!("window-overlap={DEFAULT_AUTO_WINDOW_OVERLAP}"));
        if has_keyframes {
            options.push("keyframe-until=0".into());
        }
    } else {
        match preset {
            "spectral_fast" => {
                obj.insert("steps".into(), json!(14));
                obj.insert("cfg".into(), json!(4.5));
                obj.insert("sampler".into(), json!("euler"));
                obj.insert("prompt_neg".into(), json!(DEFAULT_NEGATIVE_PROMPT));
                options.push("lora=none".into());
                options.push("spectral=on".into());
                options.push("step-cache=liteca".into());
            }
            "standard" => {
                obj.insert("steps".into(), json!(25));
                obj.insert("cfg".into(), json!(5.0));
                obj.insert("sampler".into(), json!("euler"));
                obj.insert("prompt_neg".into(), json!(DEFAULT_NEGATIVE_PROMPT));
                options.push("lora=none".into());
            }
            "master_vsr" => {
                let valid_up = validate_upscaler_ready(inv, "relayvsr")?;
                active_upscaler = Some(valid_up.clone());
                obj.insert("steps".into(), json!(20));
                obj.insert("cfg".into(), json!(5.0));
                obj.insert("sampler".into(), json!("euler"));
                obj.insert("prompt_neg".into(), json!(DEFAULT_NEGATIVE_PROMPT));
                options.push("lora=none".into());
                options.push("spectral=on".into());
                options.push("step-cache=liteca".into());
                options.push(format!("upscaler={valid_up}"));
            }
            _ => {
                attach_turbo_cfg1(obj, &mut options, true);
            }
        }
    }

    // CodecOPSD 参考视频词元压缩加速（仅在存在参考视频、Ref2VA、无滑窗/DWD 冲突时启用）
    if codec_opsd && is_ref2va && has_ref_videos && !use_windowing && !applied_dwd {
        if let Some(codec_lora) = &inv.default_codecopsd {
            options.retain(|o| o != "lora=none");
            options.push(format!("lora={codec_lora}:1.00:ref"));
            options.push("ref-tokens=codec".into());
        }
    }

    if latent_upscale && preset != "master_vsr" {
        if let Some(lu) = &inv.default_latent_upscaler_3d {
            options.push(format!("latent-upscaler={lu}:x2:denoise=0.5"));
        }
    }

    if !options.is_empty() {
        obj.insert("options".into(), json!(options));
    }
    Ok(active_upscaler)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_inv() -> ModelInventory {
        ModelInventory {
            diffusion_models: vec![
                "minimax_h3_fl2va_pruned_int8_convrot.safetensors".into(),
                "minimax_h3_ref2va_pruned_int8_convrot.safetensors".into(),
                "fasth3_omniref_8step_pruned_int8_convrot.safetensors".into(),
            ],
            text_encoders: vec!["qwen3vl_32b_minimax_h3_int8_convrot.safetensors".into()],
            vaes: vec![
                "minimax_h3_video_vae_int8_convrot.safetensors".into(),
                "minimax_h3_audio_vae_fp32.safetensors".into(),
            ],
            loras: vec![
                "minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors".into(),
                "pika_h3_flex_ref2va_v1_bf16.safetensors".into(),
                "anyflow2_h3_ref2va_33b_4step_bf16.safetensors".into(),
                "anyflow2_h3_t2va_33b_4step_bf16.safetensors".into(),
                "pi_h3_1_5_4step_dwd_adapter_int8_convrot.safetensors".into(),
                "pi_h3_1_5_2step_dwd_adapter_int8_convrot.safetensors".into(),
            ],
            upscalers: vec![
                "relayvsr_x2.safetensors".into(),
                "minimax_h3_latent_upscaler_3d_v1_bf16.safetensors".into(),
            ],
            model_patches: vec![],
            refmods: vec![],
            has_ref2va: true,
            has_fl2va: true,
            has_h3_image: false,
            has_ideogram: false,
            has_viggle_remake: false,
            has_viggle_remake_swap: false,
            has_viggle_remake_edit: false,
            has_fasth3: true,
            has_controlnet: false,
            has_pih3: true,
            has_pih3_4step: true,
            has_pih3_2step: true,
            has_anyflow2: true,
            has_codecopsd: true,
            has_latent_upscaler_3d: true,
            has_taomate_refvsr: true,
            has_video_vae_fp16: false,
            has_text_encoder: true,
            has_video_vae: true,
            has_audio_vae: true,
            has_image_vae: false,
            has_preview_tae: false,
            has_relayvsr: true,
            has_relayvsr_x4: false,
            has_seedvr2: false,
            has_seedvr2_3b: false,
            has_seedvr2_7b: false,
            default_ref2va: Some("minimax_h3_ref2va_pruned_int8_convrot.safetensors".into()),
            default_fl2va: Some("minimax_h3_fl2va_pruned_int8_convrot.safetensors".into()),
            default_fasth3: Some("fasth3_omniref_8step_pruned_int8_convrot.safetensors".into()),
            default_viggle_swap: None,
            default_viggle_edit: None,
            default_controlnet: None,
            default_h3_image: None,
            default_ideogram: None,
            default_ref2va_turbo: Some("pika_h3_flex_ref2va_v1_bf16.safetensors".into()),
            default_fl2va_turbo: Some(
                "minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors".into(),
            ),
            default_anyflow2_ref2va: Some("anyflow2_h3_ref2va_33b_4step_bf16.safetensors".into()),
            default_anyflow2_t2va: Some("anyflow2_h3_t2va_33b_4step_bf16.safetensors".into()),
            default_pih3_4step: Some("pi_h3_1_5_4step_dwd_adapter_int8_convrot.safetensors".into()),
            default_pih3_2step: Some("pi_h3_1_5_2step_dwd_adapter_int8_convrot.safetensors".into()),
            default_codecopsd: Some("codecopsd_minimax_h3_ref2va.safetensors".into()),
            default_latent_upscaler_3d: Some(
                "minimax_h3_latent_upscaler_3d_v1_bf16.safetensors".into(),
            ),
            default_taomate_adapter: Some("taomate_refvsr_adapter.safetensors".into()),
            default_taomate_upsampler: Some("taomate_refvsr_upsampler.safetensors".into()),
            video_ready: true,
            missing_for_video: vec![],
        }
    }

    #[test]
    fn test_quick_video_short_keeps_standard_cfg() {
        let inv = mock_inv();
        let mut body = json!({});
        let up = apply_quick_video_preset_options(
            body.as_object_mut().unwrap(),
            "standard",
            "auto",
            false,
            false,
            snap_minimax_frames(15.0, 24),
            false,
            false,
            false,
            false,
            false,
            &inv,
        )
        .unwrap();
        assert!(up.is_none());
        assert_eq!(body["cfg"], json!(5.0));
        assert_eq!(body["steps"], json!(25));
        assert!(body.get("prompt_neg").is_some());
        let opts: Vec<String> = serde_json::from_value(body["options"].clone()).unwrap();
        assert!(!opts.iter().any(|o| o.starts_with("window-frames=")));
    }

    #[test]
    fn test_quick_video_long_30s_master_vsr_enables_windowing_and_keeps_upscaler() {
        let inv = mock_inv();
        let mut body = json!({});
        let frames = snap_minimax_frames(30.0, 24);
        assert_eq!(frames, 736);
        let up = apply_quick_video_preset_options(
            body.as_object_mut().unwrap(),
            "master_vsr",
            "auto",
            false,
            true,
            frames,
            false,
            false,
            false,
            true,
            true,
            &inv,
        )
        .unwrap();
        assert_eq!(up.as_deref(), Some("relayvsr"));
        assert_eq!(body["cfg"], json!(1.0));
        assert_eq!(body["steps"], json!(8));
        assert_eq!(body["sampler"], json!("euler"));
        assert!(body.get("prompt_neg").is_none());
        let opts: Vec<String> = serde_json::from_value(body["options"].clone()).unwrap();
        assert!(opts.iter().any(|o| o == "window-frames=124"));
        assert!(opts.iter().any(|o| o == "window-overlap=22"));
        assert!(opts.iter().any(|o| o == "keyframe-until=0"));
        assert!(opts.iter().any(|o| o == "upscaler=relayvsr"));
        assert!(!opts.iter().any(|o| o == "ref-tokens=codec"));
        assert!(!opts.iter().any(|o| o.starts_with("spectral=")));
        assert!(!opts.iter().any(|o| o.starts_with("step-cache=")));
    }

    #[test]
    fn test_quick_video_anyflow2_pih3_and_latent_upscale() {
        let inv = mock_inv();
        let mut b1 = json!({});
        apply_quick_video_preset_options(
            b1.as_object_mut().unwrap(),
            "turbo_draft",
            "anyflow2",
            true,
            false,
            124,
            false,
            false,
            false,
            false,
            false,
            &inv,
        )
        .unwrap();
        assert_eq!(b1["steps"], json!(4));
        assert_eq!(b1["sampler"], json!("euler"));
        let o1: Vec<String> = serde_json::from_value(b1["options"].clone()).unwrap();
        assert!(o1.iter().any(|o| o == "shift=12/3"));
        assert!(o1.iter().any(|o| o.contains("anyflow2_h3_t2va")));
        assert!(o1.iter().any(|o| o.starts_with("latent-upscaler=minimax_h3_latent_upscaler_3d")));

        // Pi-H3 2step short uses dwd-adapter; 30s falls back without dwd-adapter
        let mut b2 = json!({});
        apply_quick_video_preset_options(
            b2.as_object_mut().unwrap(),
            "turbo_draft",
            "pih3_2step",
            false,
            true, // DWD active should suppress CodecOPSD
            124,
            true,
            false,
            false,
            false,
            true,
            &inv,
        )
        .unwrap();
        assert_eq!(b2["steps"], json!(2));
        let o2: Vec<String> = serde_json::from_value(b2["options"].clone()).unwrap();
        assert!(o2.iter().any(|o| o.starts_with("dwd-adapter=pi_h3_1_5_2step")));
        assert!(o2.iter().any(|o| o == "lora=none"));
        assert!(!o2.iter().any(|o| o == "ref-tokens=codec"));

        // CodecOPSD works on short Ref2VA with ref videos when no DWD/windowing
        let mut b2c = json!({});
        apply_quick_video_preset_options(
            b2c.as_object_mut().unwrap(),
            "turbo_draft",
            "auto",
            false,
            true,
            124,
            true,
            false,
            false,
            false,
            true,
            &inv,
        )
        .unwrap();
        let o2c: Vec<String> = serde_json::from_value(b2c["options"].clone()).unwrap();
        assert!(o2c.iter().any(|o| o == "ref-tokens=codec"));
        assert!(o2c.iter().any(|o| o.contains("codecopsd_minimax_h3_ref2va.safetensors:1.00:ref")));

        let mut b3 = json!({});
        apply_quick_video_preset_options(
            b3.as_object_mut().unwrap(),
            "turbo_draft",
            "pih3_2step",
            false,
            false,
            736,
            true,
            false,
            false,
            false,
            false,
            &inv,
        )
        .unwrap();
        let o3: Vec<String> = serde_json::from_value(b3["options"].clone()).unwrap();
        assert!(!o3.iter().any(|o| o.starts_with("dwd-adapter=")));
        assert!(o3.iter().any(|o| o == "window-frames=124"));
    }

    #[test]
    fn test_build_upscaler_spec_respects_tela_engine_whitelists() {
        // RelayVSR 静图：仅带 detail & seed，不带 interval/color-fix/tile
        let (spec_rv_img, label_rv_img) = build_upscaler_spec(
            "relayvsr",
            true,
            &QuickUpscaleOptions {
                detail: Some(0.75),
                interval: Some(8),
                color_fix: Some("lab".into()),
                tile: Some(512),
                seed: Some(42),
                ..Default::default()
            },
        );
        assert_eq!(spec_rv_img, "relayvsr:detail=0.75:seed=42");
        assert_eq!(label_rv_img, "2x");

        // RelayVSR 4x 视频：支持 interval
        let (spec_rv_vid, label_rv_vid) = build_upscaler_spec(
            "relayvsr-x4",
            false,
            &QuickUpscaleOptions {
                detail: Some(0.6),
                interval: Some(8),
                ..Default::default()
            },
        );
        assert_eq!(spec_rv_vid, "relayvsr-x4:detail=0.60:interval=8");
        assert_eq!(label_rv_vid, "4x");

        // SeedVR2 7B 静图 3x：支持 scale/color-fix/noise/tile/tile-overlap/seed，忽略 batch/overlap
        let (spec_s_img, label_s_img) = build_upscaler_spec(
            "seedvr2-7b",
            true,
            &QuickUpscaleOptions {
                scale: Some(3.0),
                color_fix: Some("wavelet".into()),
                noise: Some(0.06),
                tile: Some(512),
                tile_overlap: Some(64),
                batch: Some(9),
                overlap: Some(2),
                seed: Some(123),
                ..Default::default()
            },
        );
        assert_eq!(
            spec_s_img,
            "seedvr2-7b:x3:color-fix=wavelet:noise=0.06:tile=512:tile-overlap=64:seed=123"
        );
        assert_eq!(label_s_img, "3x");

        // SeedVR2 3B 视频 1.5x：自动将 batch=10 对齐为 4k+1 (=9)
        let (spec_s_vid, label_s_vid) = build_upscaler_spec(
            "seedvr2",
            false,
            &QuickUpscaleOptions {
                scale: Some(1.5),
                color_fix: Some("lab".into()),
                batch: Some(10),
                overlap: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(spec_s_vid, "seedvr2:x1.5:color-fix=lab:batch=9:overlap=1");
        assert_eq!(label_s_vid, "1.5x");
    }
}
