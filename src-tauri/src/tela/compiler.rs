//! DirectorShot -> TELA `/v1/videos` 请求编译器
//! 负责 17k+5 帧对齐、32 倍数 MP 画布、<Picture/Video/Audio K> 紧凑重排、
//! 模型与 Turbo LoRA 智能选择、以及与 TELA C++ 校验规则 100% 对齐的前置保护。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};
use crate::paths::AppPaths;
use crate::project::types::{DirectorAsset, DirectorProject, DirectorShot};
use crate::tela::doctor::{is_special_non_style_lora, validate_upscaler_ready, ModelInventory};

/// Viggle Remake 官方推荐 6 步时间节点表（对齐 runtime/tela/presets/viggle-remake.txt）
pub const VIGGLE_REMAKE_KNOTS: &str = "1.0,0.990476,0.965243,0.923077,0.8,0.631579,0.0";

/// 判断是否为内置 8 步蒸馏的 FastH3-OmniRef 主模型（严禁再叠加第二层 Turbo LoRA）
pub fn is_fasth3_model(model_name: &str) -> bool {
    model_name.to_ascii_lowercase().contains("fasth3")
}

/// 当 CFG > 1.0 且用户未填写负向提示词时自动补齐的默认画质保护负向词（TELA 强制要求 --cfg > 1.0 必传非空 --prompt-neg）
pub const DEFAULT_NEGATIVE_PROMPT: &str =
    "blurry, deformed, distorted, low quality, jitter, flicker, watermark, text, artifacts";

/// 单镜头支持的最大时长（秒），对应 24fps 下 736 帧（30.67s，17k+5 对齐）
pub const MAX_SHOT_DURATION_SEC: f64 = 30.0;
/// MiniMax-H3 单镜最大帧数（17*43 + 5 = 736，约 30.67s @ 24fps）
pub const MAX_MINIMAX_FRAMES: u32 = 736;
/// 超过 15 秒（362 帧 = 17*21 + 5）后自动开启滑窗长镜生成（恒定显存、防止超长单段退化）
pub const AUTO_WINDOW_TRIGGER_FRAMES: u32 = 362;
/// 自动滑窗默认单窗帧数（17*7 + 5 = 124，约 5.17s，兼顾 12GB–24GB 显卡显存与连贯性）
pub const DEFAULT_AUTO_WINDOW_FRAMES: u32 = 124;
/// 自动滑窗默认重叠帧数（17*1 + 5 = 22，约 0.92s，满足 MiniMax-H3 5-token 相位不变量）
pub const DEFAULT_AUTO_WINDOW_OVERLAP: u32 = 22;

/// MiniMax-H3 官方 17k + 5 帧对齐
pub fn snap_minimax_frames(duration_sec: f64, fps: u32) -> u32 {
    let sec = duration_sec.clamp(0.5, MAX_SHOT_DURATION_SEC);
    let rate = fps.max(1) as f64;
    let n = (sec * rate).round().max(5.0) as u32;
    let rem = (5 + 17 - (n % 17)) % 17;
    (n + rem).min(MAX_MINIMAX_FRAMES)
}

/// 判断目标权重或量化配置是否为 4-bit（INT4 / W4A8 / W4A4 / NVFP4），此类权重仅允许 :branch LoRA
pub fn is_4bit_model(model_name: &str, quant_profile: &str) -> bool {
    let m = model_name.to_ascii_lowercase();
    let q = quant_profile.to_ascii_lowercase();
    m.contains("int4")
        || m.contains("w4a8")
        || m.contains("w4a4")
        || m.contains("nvfp4")
        || q == "w4a8"
        || q == "nvfp4"
}

/// 归一化采样器名称，确保 100% 落在 TELA 支持的 10 个采样器集合内
pub fn sanitize_sampler(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "lcm" => "lcm",
        "euler" => "euler",
        "piflow" => "piflow",
        "res_2s" => "res_2s",
        "euler_ancestral" => "euler_ancestral",
        "res_multistep" => "res_multistep",
        "dpmpp_2m" | "dpm++_2m" => "dpmpp_2m",
        "dpmpp_2m_sde" | "dpm++_2m_sde" => "dpmpp_2m_sde",
        "er_sde" => "er_sde",
        "dpmpp_3m_sde" | "dpm++_3m_sde" => "dpmpp_3m_sde",
        _ => "euler",
    }
}

fn is_multistep_sampler(s: &str) -> bool {
    matches!(
        s,
        "res_multistep" | "dpmpp_2m" | "dpmpp_2m_sde" | "er_sde" | "dpmpp_3m_sde"
    )
}

fn supports_spectral_sampler(s: &str) -> bool {
    matches!(s, "lcm" | "euler" | "piflow" | "res_multistep" | "dpmpp_2m")
}

fn supports_liteca_sampler(s: &str) -> bool {
    matches!(s, "euler" | "res_multistep" | "dpmpp_2m")
}

/// 32 倍数 MP 视频画布尺寸计算（视频安全上限 2.5 MP）
pub fn compute_canvas_dimensions(
    aspect_ratio: &str,
    megapixels: f64,
    custom_w: u32,
    custom_h: u32,
) -> (u32, u32) {
    compute_dimensions_with_cap(aspect_ratio, megapixels, 0.2, 2.5, custom_w, custom_h)
}

/// 32 倍数 MP 静帧画布尺寸计算（支持 1K / 2K / 4K / 8MP / 16MP 原生 H3-Image 最高 16.0 MP）
pub fn compute_image_dimensions(
    aspect_ratio: &str,
    megapixels: f64,
    custom_w: u32,
    custom_h: u32,
) -> (u32, u32) {
    compute_dimensions_with_cap(aspect_ratio, megapixels, 0.5, 16.0, custom_w, custom_h)
}

fn compute_dimensions_with_cap(
    aspect_ratio: &str,
    megapixels: f64,
    min_mp: f64,
    max_mp: f64,
    custom_w: u32,
    custom_h: u32,
) -> (u32, u32) {
    let ratio: Option<(f64, f64)> = match aspect_ratio {
        "16:9" => Some((16.0, 9.0)),
        "9:16" => Some((9.0, 16.0)),
        "1:1" => Some((1.0, 1.0)),
        "4:3" => Some((4.0, 3.0)),
        "3:4" => Some((3.0, 4.0)),
        "3:2" => Some((3.0, 2.0)),
        "2:3" => Some((2.0, 3.0)),
        "4:5" => Some((4.0, 5.0)),
        "5:4" => Some((5.0, 4.0)),
        "21:9" => Some((21.0, 9.0)),
        "9:21" => Some((9.0, 21.0)),
        other => other.split_once(':').and_then(|(a, b)| {
            let rw = a.trim().parse::<f64>().ok()?;
            let rh = b.trim().parse::<f64>().ok()?;
            if rw > 0.0 && rh > 0.0 && (rw / rh) <= 6.0 && (rh / rw) <= 6.0 {
                Some((rw, rh))
            } else {
                None
            }
        }),
    };
    if let Some((rw, rh)) = ratio {
        let mp = megapixels.clamp(min_mp, max_mp);
        let scale = ((mp * 1_000_000.0) / (rw * rh)).sqrt();
        let w = (((rw * scale) / 32.0).round() as u32 * 32).max(256);
        let h = (((rh * scale) / 32.0).round() as u32 * 32).max(256);
        (w, h)
    } else {
        let w = ((custom_w.max(256) as f64 / 32.0).round() as u32 * 32).max(256);
        let h = ((custom_h.max(256) as f64 / 32.0).round() as u32 * 32).max(256);
        (w, h)
    }
}

#[derive(Debug, Clone)]
pub struct CompiledVideoRequest {
    pub body: Value,
    pub model: String,
    pub seed: i64,
    pub frames: u32,
    pub width: u32,
    pub height: u32,
}

/// 提取提示词中所有 <Picture N> / <Video N> / <Audio N> 的 0-based 槽位号
fn extract_mentioned_slots(prompt: &str) -> (BTreeSet<usize>, BTreeSet<usize>, BTreeSet<usize>) {
    let re = Regex::new(r"(?i)<(Picture|Video|Audio)\s+(\d+)\s*>").unwrap();
    let mut imgs = BTreeSet::new();
    let mut vids = BTreeSet::new();
    let mut auds = BTreeSet::new();
    for cap in re.captures_iter(prompt) {
        let kind = cap[1].to_ascii_lowercase();
        if let Ok(num) = cap[2].parse::<usize>() {
            if num >= 1 {
                let idx = num - 1;
                match kind.as_str() {
                    "picture" => {
                        imgs.insert(idx);
                    }
                    "video" => {
                        vids.insert(idx);
                    }
                    "audio" => {
                        auds.insert(idx);
                    }
                    _ => {}
                }
            }
        }
    }
    (imgs, vids, auds)
}

/// 将不连续的槽位号按紧凑顺序重新映射（例如仅引用了 Picture 4 时自动重排为 <Picture 1>）
fn select_and_compact(
    shared: &[DirectorAsset],
    local: &[DirectorAsset],
    mentioned: &BTreeSet<usize>,
    limit: usize,
) -> (Vec<String>, BTreeMap<usize, usize>) {
    let mut by_slot: BTreeMap<usize, String> = BTreeMap::new();
    let mut cursor = 0usize;
    for a in shared {
        if a.rel_path.trim().is_empty() {
            continue;
        }
        let idx = a.slot_index;
        cursor = cursor.max(idx + 1);
        if mentioned.contains(&idx) {
            by_slot.insert(idx, a.rel_path.clone());
        }
    }
    for a in local {
        if a.rel_path.trim().is_empty() {
            continue;
        }
        let idx = if by_slot.contains_key(&a.slot_index) {
            cursor
        } else {
            a.slot_index
        };
        cursor = cursor.max(idx + 1);
        by_slot.insert(idx, a.rel_path.clone());
    }

    let mut paths = Vec::new();
    let mut remap = BTreeMap::new();
    for (orig_idx, rel) in by_slot.into_iter().take(limit) {
        let new_num = paths.len() + 1;
        remap.insert(orig_idx + 1, new_num);
        paths.push(rel);
    }
    (paths, remap)
}

fn remap_prompt_tags(
    prompt: &str,
    img_map: &BTreeMap<usize, usize>,
    vid_map: &BTreeMap<usize, usize>,
    aud_map: &BTreeMap<usize, usize>,
) -> String {
    let re = Regex::new(r"(?i)<(Picture|Video|Audio)\s+(\d+)\s*>").unwrap();
    re.replace_all(prompt, |caps: &regex::Captures| {
        let raw_kind = caps[1].to_ascii_lowercase();
        let old_num: usize = caps[2].parse().unwrap_or(1);
        match raw_kind.as_str() {
            "picture" => img_map
                .get(&old_num)
                .map(|n| format!("<Picture {n}>"))
                .unwrap_or_else(|| caps[0].to_string()),
            "video" => vid_map
                .get(&old_num)
                .map(|n| format!("<Video {n}>"))
                .unwrap_or_else(|| caps[0].to_string()),
            "audio" => aud_map
                .get(&old_num)
                .map(|n| format!("<Audio {n}>"))
                .unwrap_or_else(|| caps[0].to_string()),
            _ => caps[0].to_string(),
        }
    })
    .to_string()
}

fn apply_ref_image_size_suffix(abs_path: String, ref_image_size: &str) -> String {
    let sz = ref_image_size.trim().to_ascii_lowercase();
    match sz.as_str() {
        "" | "match" => abs_path,
        "max" => format!("{abs_path}:max"),
        "1024" => format!("{abs_path}:1024x1024"),
        "1280" => format!("{abs_path}:1280x1280"),
        "1536" => format!("{abs_path}:1536x1536"),
        other if other.contains('x') || other.ends_with("mp") => format!("{abs_path}:{other}"),
        _ => abs_path,
    }
}

fn abs_str(paths: &AppPaths, rel: &str) -> AppResult<String> {
    let p: PathBuf = paths.resolve_safe_rel_path(rel)?;
    if !p.exists() {
        return Err(AppError::msg(format!("引用的素材文件不存在: {rel}")));
    }
    Ok(p.to_string_lossy().to_string())
}

#[allow(clippy::too_many_arguments)]
pub fn compile_shot_video_request(
    paths: &AppPaths,
    project: &DirectorProject,
    shot_index: usize,
    inv: &ModelInventory,
    quant_profile: &str,
    prev_take_abs_path: Option<&str>,
    source_video_abs_path: Option<&str>,
) -> AppResult<CompiledVideoRequest> {
    let shot: &DirectorShot = project
        .shots
        .get(shot_index)
        .ok_or_else(|| AppError::msg("目标分镜索引越界"))?;

    let raw_prompt =
        if project.shared.common_enabled && !project.shared.common_prompt.trim().is_empty() {
            if shot.prompt.trim().is_empty() {
                project.shared.common_prompt.trim().to_string()
            } else {
                format!(
                    "{}\n{}",
                    project.shared.common_prompt.trim(),
                    shot.prompt.trim()
                )
            }
        } else {
            shot.prompt.trim().to_string()
        };

    if raw_prompt.is_empty() && !shot.dub_mode {
        return Err(AppError::msg("请先填写该分镜的画面描述提示词"));
    }

    let (m_imgs, m_vids, m_auds) = extract_mentioned_slots(&raw_prompt);
    let (img_rels, img_map) = select_and_compact(&project.shared.images, &shot.refs, &m_imgs, 9);
    let (vid_rels, vid_map) =
        select_and_compact(&project.shared.videos, &shot.ref_videos, &m_vids, 3);
    let (aud_rels, aud_map) =
        select_and_compact(&project.shared.audios, &shot.ref_audios, &m_auds, 3);

    let final_prompt = remap_prompt_tags(&raw_prompt, &img_map, &vid_map, &aud_map);

    let mut abs_images: Vec<String> = Vec::new();
    for rel in &img_rels {
        let p = abs_str(paths, rel)?;
        abs_images.push(apply_ref_image_size_suffix(p, &shot.ref_image_size));
    }
    let mut abs_videos: Vec<String> = Vec::new();
    if let Some(sv) = source_video_abs_path {
        if shot.mode == "v2v" || shot.mode == "rv2v" {
            abs_videos.push(sv.to_string());
        }
    }
    for rel in &vid_rels {
        abs_videos.push(abs_str(paths, rel)?);
    }
    let mut abs_audios: Vec<String> = Vec::new();
    for rel in &aud_rels {
        abs_audios.push(abs_str(paths, rel)?);
    }

    // 处理 Viggle Remake 的关键帧定锚图：
    // TELA --pins 接受逗号分隔的帧序号（与 images 数组一一对应，未锚定图片填 "none"）
    let mut pin_indices: Vec<String> = Vec::new();
    if shot.remake_enabled && !shot.remake_pins.is_empty() {
        for _ in 0..abs_images.len() {
            pin_indices.push("none".to_string());
        }
        for pin in &shot.remake_pins {
            abs_images.push(abs_str(paths, &pin.rel_path)?);
            pin_indices.push(pin.frame.to_string());
        }
    }

    if shot.dub_mode && shot.remake_enabled {
        return Err(AppError::msg(
            "无损配音模式与人物换装/视频编辑重制不能同时开启，请仅启用其中一项",
        ));
    }

    let dub_src = if shot.dub_mode {
        source_video_abs_path
            .map(str::to_string)
            .or_else(|| abs_videos.first().cloned())
    } else {
        None
    };
    let has_dub = dub_src.is_some();

    let has_refmod = shot
        .refmod_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some();

    let is_remake_edit = shot.remake_enabled && shot.remake_mode.eq_ignore_ascii_case("edit");
    if shot.remake_enabled {
        if abs_videos.len() != 1 {
            return Err(AppError::msg(
                "人物换装/重制模式需要且仅能提供 1 段源视频（请在左侧导入源视频）",
            ));
        }
        if !is_remake_edit && abs_images.is_empty() && !has_refmod {
            return Err(AppError::msg(
                "人物替换（Swap）模式至少需要 1 张角色参考图、定锚图或角色固定卡（若为视频编辑擦除，请切换为「视频编辑 Edit」模式）",
            ));
        }
    }

    let wants_fasth3 = project.pipeline.use_turbo_lora
        && project.pipeline.turbo_engine == "fasth3"
        && !shot.remake_enabled
        && shot.mode != "i2v"
        && shot.mode != "fl2v"
        && inv.default_fasth3.is_some();

    let needs_ref2va = shot.mode == "r2v"
        || shot.mode == "v2v"
        || shot.mode == "rv2v"
        || !abs_images.is_empty()
        || !abs_videos.is_empty()
        || !abs_audios.is_empty()
        || shot.remake_enabled
        || shot.dub_mode
        || has_refmod
        || wants_fasth3
        || (shot.continuity_from_prev && prev_take_abs_path.is_some());

    let model = if shot.remake_enabled {
        // Viggle Remake 优先匹配专用权重：edit 模式优先 viggle_remake_edit，swap 模式优先 viggle_remake_swap
        if is_remake_edit {
            inv.default_viggle_edit
                .clone()
                .or_else(|| inv.default_viggle_swap.clone())
                .or_else(|| inv.default_ref2va.clone())
        } else {
            inv.default_viggle_swap
                .clone()
                .or_else(|| inv.default_ref2va.clone())
        }
    } else if wants_fasth3 {
        inv.default_fasth3
            .clone()
            .or_else(|| inv.default_ref2va.clone())
    } else if needs_ref2va {
        project
            .pipeline
            .ref2va_model
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| inv.default_ref2va.clone())
            .or_else(|| inv.default_fl2va.clone())
    } else {
        project
            .pipeline
            .fl2va_model
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| inv.default_fl2va.clone())
            .or_else(|| inv.default_ref2va.clone())
    }
    .ok_or_else(|| AppError::msg("未找到可用的 MiniMax-H3 视频主模型"))?;

    let is_fasth3 = is_fasth3_model(&model);
    let is_ref2va_model = model.to_ascii_lowercase().contains("ref2va") || is_fasth3;
    let use_branch_lora = is_4bit_model(&model, quant_profile);

    let (width, height) = compute_canvas_dimensions(
        &project.canvas.aspect_ratio,
        project.canvas.megapixels,
        project.canvas.custom_width,
        project.canvas.custom_height,
    );
    let frames = snap_minimax_frames(shot.duration_sec, project.canvas.fps);

    let seed = if project.pipeline.auto_random_seed || project.pipeline.seed < 0 {
        rand::random::<u32>() as i64 % 2_000_000_000 + 1
    } else {
        project.pipeline.seed
    };

    let mut body = json!({
        "model": model,
        "prompt": final_prompt,
        "width": width,
        "height": height,
        "frames": frames,
        "seed": seed,
        "preview": "auto",
        "pix_fmt": "yuv420p"
    });

    let obj = body.as_object_mut().unwrap();

    // 音频模式：TELA 对 --audio forced 严格校验（多条独立音频或无源音轨时会拒收）
    let eff_audio = if shot.audio_override {
        shot.audio_mode.as_str()
    } else {
        project.canvas.audio_mode.as_str()
    };
    let can_force_audio = shot.remake_enabled
        || (!abs_videos.is_empty() && abs_audios.len() <= 1)
        || (abs_videos.is_empty() && abs_audios.len() == 1);
    let tela_audio = match eff_audio {
        "mute" => "none",
        "source" if can_force_audio => "forced",
        _ => "generate",
    };
    obj.insert("audio".into(), json!(tela_audio));

    // 首尾帧
    let mut has_first_or_last_frame = false;
    if shot.mode == "i2v" || shot.mode == "fl2v" {
        if let Some(sf) = &shot.start_frame {
            obj.insert("first_frame".into(), json!(abs_str(paths, &sf.rel_path)?));
            has_first_or_last_frame = true;
        }
    }
    if shot.mode == "fl2v" {
        if let Some(ef) = &shot.end_frame {
            obj.insert("last_frame".into(), json!(abs_str(paths, &ef.rel_path)?));
            has_first_or_last_frame = true;
        }
    }

    if !abs_images.is_empty() {
        obj.insert("images".into(), json!(abs_images));
    }
    if !abs_videos.is_empty() {
        obj.insert("videos".into(), json!(abs_videos));
    }
    if !abs_audios.is_empty() {
        obj.insert("audios".into(), json!(abs_audios));
    }

    // Viggle Remake
    if shot.remake_enabled {
        obj.insert("remake".into(), json!(true));
        if !pin_indices.is_empty() {
            obj.insert("pins".into(), json!(pin_indices.join(",")));
        }
    }

    // 组装 TELA 原生 options 数组
    let mut options: Vec<String> = Vec::new();
    let mut effective_steps = project.pipeline.steps;
    let mut effective_sampler = sanitize_sampler(&project.pipeline.sampler);
    let mut applied_any_lora = false;
    let mut applied_dwd_adapter = false;
    let mut use_remake_knots = false;

    // 局部重绘蒙版与人脸修复（TELA --mask 必须配套 --canvas，且不可与 --dub 同时开启）
    let mut has_mask = false;
    let mut has_facefix = false;
    if !has_dub {
        if let Some(mask_rel) = shot
            .mask_rel_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let canvas_abs: Option<String> = if let Some(sf) = &shot.start_frame {
                abs_str(paths, &sf.rel_path).ok()
            } else if let Some(sv) = source_video_abs_path {
                Some(sv.to_string())
            } else {
                shot.active_take_id
                    .as_deref()
                    .and_then(|aid| shot.takes.iter().find(|t| t.id == aid))
                    .or_else(|| shot.takes.first())
                    .and_then(|t| abs_str(paths, &t.rel_path).ok())
            };

            if let Some(canvas_path) = canvas_abs {
                let mask_abs = abs_str(paths, mask_rel)?;
                let mut mask_spec = mask_abs;
                if shot.mask_grow > 0 {
                    mask_spec.push_str(&format!(":grow={}", shot.mask_grow.min(128)));
                }
                if shot.mask_feather > 0 {
                    mask_spec.push_str(&format!(":feather={}", shot.mask_feather.min(256)));
                }
                options.push(format!("canvas={canvas_path}"));
                options.push(format!("mask={mask_spec}"));
                options.push(format!("denoise={:.2}", shot.mask_denoise.clamp(0.05, 1.0)));
                // TELA 要求 --facefix 不得与 --remake / --first-frame / --last-frame / --pins / --dub 同时开启
                if shot.facefix && !shot.remake_enabled && !has_first_or_last_frame {
                    options.push("facefix=on".to_string());
                    has_facefix = true;
                }
                has_mask = true;
            }
        }
    }

    // 无损 AI 配音：映射原生 --dub（强制 audio=generate，禁用超分/蒙版/续拍/DWD）
    if let Some(src) = &dub_src {
        options.push(format!("dub={src}"));
        obj.insert("audio".into(), json!("generate"));
    }

    // 顺延续写：映射原生 --extend（不得与 --dub / --mask 同时使用；且 TELA 禁止 --extend 与 --audio forced 组合）
    let mut has_extend = false;
    if shot.continuity_from_prev && !has_dub && !has_mask {
        if let Some(prev_mp4) = prev_take_abs_path {
            let ov = shot.continuity_overlap.clamp(5, 60);
            options.push(format!("extend={prev_mp4}:{ov}:tail"));
            if shot.continuity_redraw > 0.0 {
                options.push(format!(
                    "prefix-noise-aug={:.3}",
                    shot.continuity_redraw.clamp(0.0, 0.5)
                ));
            }
            if obj.get("audio").and_then(|v| v.as_str()) == Some("forced") {
                obj.insert("audio".into(), json!("generate"));
            }
            has_extend = true;
        }
    }

    // ControlNet-Union v2 结构控制前置检测（与 windowing / dub / mask / 4-bit 互斥）
    let mut has_controlnet = false;
    if let Some(ctrl_rel) = shot
        .control_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if use_branch_lora {
            return Err(AppError::msg(
                "ControlNet 结构控制仅支持 INT8 / BF16 主模型，不支持 4-bit 量化权重",
            ));
        }
        if has_dub || has_mask {
            return Err(AppError::msg(
                "ControlNet 结构控制暂不支持与局部蒙版或无损配音同时开启",
            ));
        }
        if frames > AUTO_WINDOW_TRIGGER_FRAMES || project.pipeline.window_frames > 0 {
            return Err(AppError::msg(
                "ControlNet 结构控制暂不支持超过 15 秒的滑窗长镜，请将本镜时长控制在 15 秒以内并关闭滑窗",
            ));
        }
        let cn_file = inv.default_controlnet.clone().ok_or_else(|| {
            AppError::msg("未检测到 ControlNet-Union v2 权重，请先在「模型中心」安装后再试")
        })?;
        let ctrl_abs = abs_str(paths, ctrl_rel)?;
        let strength = shot.control_strength.clamp(0.05, 2.0);
        let start = shot.control_start.clamp(0.0, 1.0);
        let end = shot.control_end.clamp(start, 1.0);
        options.push(format!(
            "controlnet={cn_file}:{strength:.2}:{start:.2}:{end:.2}"
        ));
        options.push(format!("control={ctrl_abs}"));
        has_controlnet = true;
    }

    // 超长镜自动滑窗：单镜超过 15s（362 帧）且未手动指定单窗帧数时，自动开启滑窗长镜（恒定显存）
    let auto_windowing = project.pipeline.window_frames == 0
        && frames > AUTO_WINDOW_TRIGGER_FRAMES
        && !has_dub
        && !has_mask
        && !has_controlnet;
    let effective_window_frames = if project.pipeline.window_frames > 0 && !has_controlnet {
        project.pipeline.window_frames
    } else if auto_windowing {
        DEFAULT_AUTO_WINDOW_FRAMES
    } else {
        0
    };
    let effective_window_overlap = if effective_window_frames > 0 {
        if project.pipeline.window_overlap > 0 {
            project.pipeline.window_overlap
        } else {
            DEFAULT_AUTO_WINDOW_OVERLAP
        }
    } else {
        0
    };
    let has_windowing = effective_window_frames > 0;

    // 极速加速策略与特殊模型调度：
    // 1) Viggle Remake 严格遵循官方 viggle-remake.txt 配方（lora=none + 6 步 knots + euler + cfg=1.0）
    // 2) FastH3-OmniRef-8step 已内置 8 步蒸馏（严禁再叠 Turbo LoRA，自动 8 步 + euler + cfg=1.0）
    // 3) π-H3 1.5 DWD Adapter（4步/2步）：经 dwd-adapter= 挂载（不兼容滑窗/dub 时自动回落标准 Turbo LoRA）
    // 4) AnyFlow 2.0（4步）：steps=4 + euler + shift=12/3 + spark=on
    // 5) 默认 Turbo LoRA（Pika Flex 6步 / FL2V 8步）
    if shot.remake_enabled {
        effective_sampler = "euler";
        effective_steps = 0; // 由官方 knots 精确控制 6 步日程
        use_remake_knots = true;
        options.push(format!("knots={VIGGLE_REMAKE_KNOTS}"));
        options.push("spark=on".to_string());
        if !has_windowing {
            options.push("keyframe-until=0.9".to_string());
        }
    } else if is_fasth3 {
        effective_steps = 8;
        effective_sampler = "euler";
    } else if project.pipeline.use_turbo_lora {
        let engine = project.pipeline.turbo_engine.as_str();
        let can_use_dwd = !has_windowing && !has_dub && !shot.remake_enabled;
        if can_use_dwd && (engine == "pih3_4step" || engine == "pih3_2step") {
            let dwd_file = if engine == "pih3_2step" {
                inv.default_pih3_2step
                    .clone()
                    .or_else(|| inv.default_pih3_4step.clone())
            } else {
                inv.default_pih3_4step
                    .clone()
                    .or_else(|| inv.default_pih3_2step.clone())
            };
            if let Some(dwd) = dwd_file {
                let is_2step = dwd.to_ascii_lowercase().contains("2step");
                effective_steps = if is_2step { 2 } else { 4 };
                effective_sampler = "euler";
                options.push(format!("dwd-adapter={dwd}"));
                applied_dwd_adapter = true;
            }
        }

        if !applied_dwd_adapter {
            let turbo_lora = if engine == "anyflow2" {
                if is_ref2va_model {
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
            } else if is_ref2va_model {
                project
                    .pipeline
                    .ref2va_turbo_lora
                    .clone()
                    .filter(|s| !s.is_empty())
                    .or_else(|| inv.default_ref2va_turbo.clone())
            } else {
                project
                    .pipeline
                    .fl2va_turbo_lora
                    .clone()
                    .filter(|s| !s.is_empty())
                    .or_else(|| inv.default_fl2va_turbo.clone())
            };
            if let Some(lora_name) = turbo_lora {
                let low_lora = lora_name.to_ascii_lowercase();
                if low_lora.contains("anyflow2") {
                    effective_steps = 4;
                    effective_sampler = "euler";
                    options.push("shift=12/3".to_string());
                    options.push("spark=on".to_string());
                } else if project.pipeline.preset == "turbo_draft" {
                    if low_lora.contains("8step") {
                        effective_steps = 8;
                        effective_sampler = "euler";
                    } else if low_lora.contains("pika_h3_flex") {
                        effective_steps = 6;
                        effective_sampler = "lcm";
                    }
                }
                let strength = project.pipeline.turbo_strength.clamp(0.1, 2.0);
                let mode = if use_branch_lora { "branch" } else { "fold" };
                options.push(format!("lora={lora_name}:{strength:.2}:{mode}"));
                applied_any_lora = true;
            }
        }
    }

    // 用户自定义分镜风格 LoRA（自动过滤 DWD/CodecOPSD/TaoMate 特殊适配器防止误挂载崩溃）
    if !applied_dwd_adapter {
        for l in &shot.loras {
            if l.active && !l.name.trim().is_empty() && !is_special_non_style_lora(&l.name) {
                let mode = if use_branch_lora || l.mode == "branch" {
                    "branch"
                } else {
                    "fold"
                };
                options.push(format!(
                    "lora={}:{:.2}:{}",
                    l.name.trim(),
                    l.strength.clamp(-2.0, 2.0),
                    mode
                ));
                applied_any_lora = true;
            }
        }
    }

    // CodecOPSD 参考视频加速（仅在存在参考视频、Ref2VA 模型且无 ControlNet/滑窗/DWD 冲突时启用）
    if project.pipeline.codec_opsd
        && is_ref2va_model
        && !abs_videos.is_empty()
        && !has_controlnet
        && !has_windowing
        && !applied_dwd_adapter
        && !shot.remake_enabled
    {
        if let Some(codec_lora) = &inv.default_codecopsd {
            options.push(format!("lora={codec_lora}:1.00:ref"));
            options.push("ref-tokens=codec".to_string());
            applied_any_lora = true;
        }
    }

    // 关闭 Turbo LoRA 且无附加 LoRA 时显式传 lora=none，防止服务端 default.txt 的 LoRA 意外叠加
    if !applied_any_lora {
        options.push("lora=none".to_string());
    }

    // 滑窗长镜模式强制 CFG=1.0；若原配置依赖 CFG>1.0 且未启用任何 LoRA（且非 FastH3/Remake），自动补装对应的 CFG-Free 蒸馏 Turbo LoRA
    if has_windowing
        && !applied_any_lora
        && !applied_dwd_adapter
        && !is_fasth3
        && !shot.remake_enabled
        && project.pipeline.cfg > 1.0
    {
        let fallback_turbo = if is_ref2va_model {
            project
                .pipeline
                .ref2va_turbo_lora
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| inv.default_ref2va_turbo.clone())
        } else {
            project
                .pipeline
                .fl2va_turbo_lora
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| inv.default_fl2va_turbo.clone())
        };
        if let Some(lora_name) = fallback_turbo {
            options.retain(|o| o != "lora=none");
            let low_lora = lora_name.to_ascii_lowercase();
            if low_lora.contains("anyflow2") {
                effective_steps = 4;
                effective_sampler = "euler";
                options.push("shift=12/3".to_string());
                options.push("spark=on".to_string());
            } else if low_lora.contains("8step") {
                effective_steps = 8;
                effective_sampler = "euler";
            } else if low_lora.contains("pika_h3_flex") {
                effective_steps = 6;
                effective_sampler = "lcm";
            } else {
                effective_steps = effective_steps.clamp(6, 16);
                effective_sampler = "euler";
            }
            let strength = project.pipeline.turbo_strength.clamp(0.1, 2.0);
            let mode = if use_branch_lora { "branch" } else { "fold" };
            options.push(format!("lora={lora_name}:{strength:.2}:{mode}"));
        }
    }

    // CFG 与负向提示词：
    // 1) Turbo LoRA / DWD / FastH3 / Viggle Remake / 滑窗模式强制 cfg=1.0
    // 2) cfg > 1.0 时 TELA 强制要求非空 prompt_neg，若用户留空则自动注入默认画质保护负向词
    let effective_cfg = if project.pipeline.use_turbo_lora
        || has_windowing
        || is_fasth3
        || shot.remake_enabled
        || applied_dwd_adapter
    {
        1.0
    } else if project.pipeline.cfg > 1.0 {
        project.pipeline.cfg.clamp(1.0, 12.0)
    } else {
        1.0
    };
    obj.insert("cfg".into(), json!(effective_cfg));
    if effective_cfg > 1.0 {
        let neg = project.pipeline.negative_prompt.trim();
        let final_neg = if neg.is_empty() {
            DEFAULT_NEGATIVE_PROMPT
        } else {
            neg
        };
        obj.insert("prompt_neg".into(), json!(final_neg));
    }

    // 多窗长视频：通过 TELA 原生 options 传递 window-frames/window-overlap（同时兼容 tela serve 与 CLI），
    // 禁用多步采样器避免窗口融合冲突，首尾帧场景自动附加 keyframe-until=0 避免 pack_windows 拒收
    if has_windowing {
        if is_multistep_sampler(effective_sampler) {
            effective_sampler = "euler";
        }
        options.push(format!("window-frames={effective_window_frames}"));
        if effective_window_overlap > 0 {
            options.push(format!("window-overlap={effective_window_overlap}"));
        }
        if has_first_or_last_frame {
            options.push("keyframe-until=0".to_string());
        }
    }

    // 光谱追踪加速：TELA 禁止与 extend / dub / remake / mask / window_frames / controlnet / dwd 组合
    let spectral_requested =
        project.pipeline.spectral_mode == "on" || project.pipeline.spectral_mode == "speed";
    let can_use_spectral = spectral_requested
        && !has_windowing
        && !has_extend
        && !has_dub
        && !has_mask
        && !shot.remake_enabled
        && !has_controlnet
        && !applied_dwd_adapter;
    if can_use_spectral {
        if !supports_spectral_sampler(effective_sampler) {
            effective_sampler = "euler";
        }
        options.push(format!("spectral={}", project.pipeline.spectral_mode));
    }

    if !use_remake_knots && effective_steps > 0 {
        obj.insert("steps".into(), json!(effective_steps));
    }
    obj.insert("sampler".into(), json!(effective_sampler));

    // 步数缓存：liteca 需确定性 ODE 采样器且 >= 10 步；滑窗 / ControlNet / DWD 模式不开启
    if !has_windowing
        && !has_controlnet
        && !applied_dwd_adapter
        && project.pipeline.step_cache != "off"
        && !project.pipeline.step_cache.is_empty()
    {
        let cache = project.pipeline.step_cache.as_str();
        let allow_cache = match cache {
            "liteca" => effective_steps >= 10 && supports_liteca_sampler(effective_sampler),
            "tea" => effective_steps >= 6 && effective_sampler != "res_2s",
            _ => false,
        };
        if allow_cache {
            options.push(format!("step-cache={cache}"));
        }
    }

    // 角色固定卡：--refmod（TELA 严格要求 strength 在 [0, 1] 区间）
    if let Some(rm) = shot
        .refmod_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        options.push(format!(
            "refmod={rm}:{:.2}",
            shot.refmod_strength.clamp(0.0, 1.0)
        ));
    }

    // 联动像素超分器：RelayVSR 2x/4x / SeedVR2 3B/7B（TELA 禁止与 --dub 或 --latent-upscaler 同时开启）
    let has_pixel_upscaler =
        !has_dub && project.pipeline.upscaler != "none" && !project.pipeline.upscaler.is_empty();

    // 潜空间 3D 2x 精修：TELA --latent-upscaler
    // 严格遵守 TELA 互斥规则：
    // 1) 不得与像素 --upscaler / --remake / --facefix / --dub / --extend 同时开启
    // 2) 与 --controlnet 同时开启时禁止两阶段精修 (:denoise=)，仅允许纯放大 (:x2)
    // 3) 纯放大 (:x2) 不得与 --dwd-adapter 同时开启
    if project.pipeline.latent_upscaler == "h3_3d"
        && !has_pixel_upscaler
        && !shot.remake_enabled
        && !has_facefix
        && !has_dub
        && !has_extend
    {
        if let Some(lu) = &inv.default_latent_upscaler_3d {
            if has_controlnet {
                if !applied_dwd_adapter {
                    options.push(format!("latent-upscaler={lu}:x2"));
                }
            } else {
                options.push(format!("latent-upscaler={lu}:x2:denoise=0.5"));
            }
        }
    }

    if has_pixel_upscaler {
        let valid_up = validate_upscaler_ready(inv, &project.pipeline.upscaler)?;
        options.push(format!("upscaler={valid_up}"));
    }

    if !options.is_empty() {
        obj.insert("options".into(), json!(options));
    }

    Ok(CompiledVideoRequest {
        body,
        model,
        seed,
        frames,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::store::build_default_project;

    fn mock_inventory(ref2va: &str) -> ModelInventory {
        ModelInventory {
            diffusion_models: vec![ref2va.to_string()],
            text_encoders: vec!["qwen3vl_32b_minimax_h3_int8_convrot.safetensors".into()],
            vaes: vec![
                "minimax_h3_video_vae_int8_convrot.safetensors".into(),
                "minimax_h3_audio_vae_fp32.safetensors".into(),
            ],
            loras: vec!["pika_h3_flex_ref2va_v1_bf16.safetensors".into()],
            upscalers: vec![],
            model_patches: vec![],
            refmods: vec![],
            has_ref2va: true,
            has_fl2va: false,
            has_h3_image: false,
            has_ideogram: false,
            has_viggle_remake: true,
            has_viggle_remake_swap: true,
            has_viggle_remake_edit: true,
            has_fasth3: true,
            has_controlnet: true,
            has_pih3: true,
            has_pih3_4step: true,
            has_pih3_2step: true,
            has_anyflow2: true,
            has_codecopsd: true,
            has_latent_upscaler_3d: true,
            has_taomate_refvsr: false,
            has_video_vae_fp16: true,
            has_text_encoder: true,
            has_video_vae: true,
            has_audio_vae: true,
            has_image_vae: false,
            has_preview_tae: false,
            has_relayvsr: false,
            has_relayvsr_x4: false,
            has_seedvr2: false,
            has_seedvr2_3b: false,
            has_seedvr2_7b: false,
            default_ref2va: Some(ref2va.to_string()),
            default_fl2va: None,
            default_fasth3: Some("fasth3_omniref_8step_pruned_int8_convrot.safetensors".into()),
            default_viggle_swap: Some("viggle_remake_swap_pruned_int8_convrot.safetensors".into()),
            default_viggle_edit: Some("viggle_remake_edit_pruned_int8_convrot.safetensors".into()),
            default_controlnet: Some(
                "minimax_h3_fun_controlnet_union_2.0_pruned_int8_convrot.safetensors".into(),
            ),
            default_h3_image: None,
            default_ideogram: None,
            default_ref2va_turbo: Some("pika_h3_flex_ref2va_v1_bf16.safetensors".into()),
            default_fl2va_turbo: None,
            default_anyflow2_ref2va: Some("anyflow2_h3_ref2va_33b_4step_bf16.safetensors".into()),
            default_anyflow2_t2va: Some("anyflow2_h3_t2va_33b_4step_bf16.safetensors".into()),
            default_pih3_4step: Some("pi_h3_1_5_4step_dwd_adapter_int8_convrot.safetensors".into()),
            default_pih3_2step: Some("pi_h3_1_5_2step_dwd_adapter_int8_convrot.safetensors".into()),
            default_codecopsd: Some("codecopsd_minimax_h3_ref2va.safetensors".into()),
            default_latent_upscaler_3d: Some(
                "minimax_h3_latent_upscaler_3d_v1_bf16.safetensors".into(),
            ),
            default_taomate_adapter: None,
            default_taomate_upsampler: None,
            video_ready: true,
            missing_for_video: vec![],
        }
    }

    fn mock_paths() -> AppPaths {
        let tmp = std::env::temp_dir().join("tela_studio_compiler_test");
        AppPaths {
            portable: false,
            root_dir: tmp.clone(),
            models_dir: tmp.join("models"),
            projects_dir: tmp.join("projects"),
            outputs_dir: tmp.join("outputs"),
            data_dir: tmp.join("data"),
            cache_dir: tmp.join("cache"),
            spill_dir: tmp.join("spill"),
            live_preview_dir: tmp.join("preview"),
            logs_dir: tmp.join("logs"),
            config_path: tmp.join("config.json"),
            tela_runtime_dir: tmp.join("runtime"),
            tela_bin: tmp.join("tela.exe"),
            ffmpeg_bin: tmp.join("ffmpeg.exe"),
            ffprobe_bin: tmp.join("ffprobe.exe"),
        }
    }

    #[test]
    fn test_snap_minimax_frames() {
        assert_eq!(snap_minimax_frames(5.0, 24), 124); // 120 -> 17*7+5 = 124
        assert_eq!(snap_minimax_frames(3.0, 24), 73); // 72 -> 17*4+5 = 73
        assert_eq!(snap_minimax_frames(0.5, 24), 22); // 12 -> 17*1+5 = 22
        assert_eq!(snap_minimax_frames(15.0, 24), 362); // 360 -> 17*21+5 = 362
        assert_eq!(snap_minimax_frames(20.0, 24), 481); // 480 -> 17*28+5 = 481
        assert_eq!(snap_minimax_frames(25.0, 24), 600); // 600 -> 17*35+5 = 600
        assert_eq!(snap_minimax_frames(30.0, 24), 736); // 720 -> 17*43+5 = 736
        assert_eq!(snap_minimax_frames(45.0, 24), 736); // clamped to 30s / 736f
        assert_eq!(snap_minimax_frames(30.0, 24) % 17, 5);
    }

    #[test]
    fn test_auto_windowing_for_long_shot_over_15s() {
        let paths = mock_paths();
        let inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");
        let mut proj = build_default_project(Some("LongShot".into()), Some("blank"), Some("16:9"));
        proj.shots[0].prompt = "Continuous tracking shot through a neon rainy alley".into();
        proj.shots[0].duration_sec = 25.0;
        proj.pipeline.preset = "standard".into();
        proj.pipeline.use_turbo_lora = false;
        proj.pipeline.steps = 25;
        proj.pipeline.cfg = 5.0;
        proj.pipeline.sampler = "dpmpp_2m".into();
        proj.pipeline.spectral_mode = "on".into();
        proj.pipeline.step_cache = "liteca".into();

        let compiled =
            compile_shot_video_request(&paths, &proj, 0, &inv, "auto", None, None).unwrap();
        assert_eq!(compiled.frames, 600);
        assert_eq!(compiled.body["cfg"], json!(1.0));
        assert!(compiled.body.get("prompt_neg").is_none());
        assert!(compiled.body.get("window_frames").is_none());
        assert!(compiled.body.get("window_overlap").is_none());
        assert!(matches!(
            compiled.body["sampler"].as_str(),
            Some("euler") | Some("lcm")
        ));
        let opts: Vec<String> = serde_json::from_value(compiled.body["options"].clone()).unwrap();
        assert!(opts.iter().any(|o| o == "window-frames=124"));
        assert!(opts.iter().any(|o| o == "window-overlap=22"));
        assert!(opts
            .iter()
            .any(|o| o.starts_with("lora=pika_h3_flex_ref2va_v1_bf16.safetensors:")));
        assert!(!opts.iter().any(|o| o == "lora=none"));
        assert!(!opts.iter().any(|o| o.starts_with("spectral=")));
        assert!(!opts.iter().any(|o| o.starts_with("step-cache=")));
    }

    #[test]
    fn test_auto_windowing_with_start_frame_adds_keyframe_until_zero() {
        let paths = mock_paths();
        std::fs::create_dir_all(paths.projects_dir.join("p1")).unwrap();
        let img = paths.projects_dir.join("p1/start.png");
        std::fs::write(&img, b"fake").unwrap();

        let inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");
        let mut proj = build_default_project(Some("LongI2V".into()), Some("blank"), Some("16:9"));
        proj.shots[0].mode = "i2v".into();
        proj.shots[0].prompt = "Slow camera orbit".into();
        proj.shots[0].duration_sec = 20.0;
        proj.shots[0].start_frame = Some(crate::project::types::DirectorMediaRef {
            rel_path: "projects/p1/start.png".into(),
            original_name: Some("start.png".into()),
            width: None,
            height: None,
            duration_sec: None,
        });

        let compiled =
            compile_shot_video_request(&paths, &proj, 0, &inv, "auto", None, None).unwrap();
        assert_eq!(compiled.frames, 481);
        let opts: Vec<String> = serde_json::from_value(compiled.body["options"].clone()).unwrap();
        assert!(opts.iter().any(|o| o == "window-frames=124"));
        assert!(opts.iter().any(|o| o == "window-overlap=22"));
        assert!(opts.iter().any(|o| o == "keyframe-until=0"));

        let _ = std::fs::remove_file(&img);
    }

    #[test]
    fn test_compute_canvas_dimensions() {
        let (w, h) = compute_canvas_dimensions("16:9", 0.45, 864, 480);
        assert_eq!(w % 32, 0);
        assert_eq!(h % 32, 0);
        assert!(w > h);
    }

    #[test]
    fn test_compute_extended_aspect_ratios() {
        for (ratio, expect_landscape) in [
            ("16:9", true),
            ("9:16", false),
            ("4:3", true),
            ("3:4", false),
            ("3:2", true),
            ("2:3", false),
            ("5:4", true),
            ("4:5", false),
            ("21:9", true),
            ("9:21", false),
            ("16:10", true),
        ] {
            let (w, h) = compute_canvas_dimensions(ratio, 0.5, 864, 480);
            assert_eq!(w % 32, 0, "width for {ratio} must be 32-aligned");
            assert_eq!(h % 32, 0, "height for {ratio} must be 32-aligned");
            assert!(w >= 256 && h >= 256, "dims for {ratio} too small: {w}x{h}");
            if expect_landscape {
                assert!(w > h, "expected landscape for {ratio}, got {w}x{h}");
            } else {
                assert!(h > w, "expected portrait for {ratio}, got {w}x{h}");
            }
        }
        let (sq_w, sq_h) = compute_canvas_dimensions("1:1", 0.5, 864, 480);
        assert_eq!(sq_w, sq_h);
        assert_eq!(sq_w % 32, 0);
    }

    #[test]
    fn test_compute_image_dimensions_4k_not_clamped_to_2k() {
        let (w2k, h2k) = compute_image_dimensions("16:9", 2.2, 1024, 1024);
        let (w4k, h4k) = compute_image_dimensions("16:9", 4.0, 1024, 1024);
        let (w16m, h16m) = compute_image_dimensions("1:1", 16.0, 1024, 1024);
        assert_eq!(w4k % 32, 0);
        assert_eq!(h4k % 32, 0);
        assert!(w4k > w2k && h4k > h2k);
        assert!(w4k >= 2560);
        assert_eq!((w16m, h16m), (4000, 4000));
    }

    #[test]
    fn test_ref_image_size_suffix_formatting() {
        assert_eq!(apply_ref_image_size_suffix("/a.png".into(), "match"), "/a.png");
        assert_eq!(apply_ref_image_size_suffix("/a.png".into(), "max"), "/a.png:max");
        assert_eq!(
            apply_ref_image_size_suffix("/a.png".into(), "1024"),
            "/a.png:1024x1024"
        );
        assert_eq!(
            apply_ref_image_size_suffix("/a.png".into(), "1280"),
            "/a.png:1280x1280"
        );
        assert_eq!(
            apply_ref_image_size_suffix("/a.png".into(), "1536"),
            "/a.png:1536x1536"
        );
    }

    #[test]
    fn test_compact_tag_remap() {
        let shared = vec![
            DirectorAsset {
                id: "a1".into(),
                kind: "image".into(),
                slot_index: 0,
                alias: "背景".into(),
                rel_path: "projects/p1/assets/bg.png".into(),
                original_name: None,
                thumb_rel_path: None,
            },
            DirectorAsset {
                id: "a2".into(),
                kind: "image".into(),
                slot_index: 3,
                alias: "女主".into(),
                rel_path: "projects/p1/assets/girl.png".into(),
                original_name: None,
                thumb_rel_path: None,
            },
        ];
        let prompt = "特写 <Picture 4> 在雨中回头微笑";
        let (mi, mv, ma) = extract_mentioned_slots(prompt);
        let (paths, img_map) = select_and_compact(&shared, &[], &mi, 9);
        assert_eq!(paths, vec!["projects/p1/assets/girl.png"]);
        let remapped = remap_prompt_tags(prompt, &img_map, &BTreeMap::new(), &BTreeMap::new());
        assert_eq!(remapped, "特写 <Picture 1> 在雨中回头微笑");
        assert!(mv.is_empty() && ma.is_empty());
    }

    #[test]
    fn test_cfg_gt_1_auto_injects_prompt_neg_and_lora_none() {
        let paths = mock_paths();
        let inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");
        let mut proj = build_default_project(Some("Test".into()), Some("blank"), Some("16:9"));
        proj.shots[0].prompt = "A sunlit cafe street".into();
        proj.pipeline.preset = "standard".into();
        proj.pipeline.use_turbo_lora = false;
        proj.pipeline.steps = 25;
        proj.pipeline.cfg = 5.0;
        proj.pipeline.sampler = "heun".into(); // legacy invalid sampler

        let compiled =
            compile_shot_video_request(&paths, &proj, 0, &inv, "auto", None, None).unwrap();
        assert_eq!(compiled.body["cfg"], json!(5.0));
        assert_eq!(compiled.body["prompt_neg"], json!(DEFAULT_NEGATIVE_PROMPT));
        assert_eq!(compiled.body["sampler"], json!("euler"));
        let opts: Vec<String> = serde_json::from_value(compiled.body["options"].clone()).unwrap();
        assert!(opts.iter().any(|o| o == "lora=none"));
    }

    #[test]
    fn test_spectral_suppressed_when_extend_active_and_int4_uses_branch() {
        let paths = mock_paths();
        let inv = mock_inventory("minimax-h3-ref2va-int4.safetensors");
        let mut proj = build_default_project(Some("Test".into()), Some("comic_r2v"), Some("16:9"));
        proj.shots[1].prompt = "Continue camera pan".into();
        proj.shots[1].continuity_from_prev = true;
        proj.pipeline.spectral_mode = "on".into();
        proj.pipeline.use_turbo_lora = true;
        proj.pipeline.preset = "turbo_draft".into();
        proj.shots[1].refmod_id = Some("hero".into());
        proj.shots[1].refmod_strength = 1.8; // out-of-range input should clamp to 1.0

        let compiled = compile_shot_video_request(
            &paths,
            &proj,
            1,
            &inv,
            "w4a8",
            Some("L:/prev.mp4"),
            None,
        )
        .unwrap();
        assert_eq!(compiled.body["cfg"], json!(1.0));
        assert!(compiled.body.get("prompt_neg").is_none());
        let opts: Vec<String> = serde_json::from_value(compiled.body["options"].clone()).unwrap();
        assert!(!opts.iter().any(|o| o.starts_with("spectral=")));
        assert!(opts.iter().any(|o| o.starts_with("extend=")));
        assert!(opts.iter().any(|o| o.ends_with(":branch")));
        assert!(opts.iter().any(|o| o == "refmod=hero:1.00"));
    }

    #[test]
    fn test_viggle_remake_edit_selects_edit_model_and_official_knots() {
        let paths = mock_paths();
        let inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");
        let mut proj = build_default_project(Some("Remake".into()), Some("blank"), Some("16:9"));
        proj.shots[0].mode = "v2v".into();
        proj.shots[0].prompt = "Remove background sign".into();
        proj.shots[0].remake_enabled = true;
        proj.shots[0].remake_mode = "edit".into();
        proj.pipeline.use_turbo_lora = true;

        let compiled = compile_shot_video_request(
            &paths,
            &proj,
            0,
            &inv,
            "int8",
            None,
            Some("L:/src.mp4"),
        )
        .unwrap();
        assert_eq!(
            compiled.model,
            "viggle_remake_edit_pruned_int8_convrot.safetensors"
        );
        assert_eq!(compiled.body["cfg"], json!(1.0));
        assert_eq!(compiled.body["sampler"], json!("euler"));
        assert!(compiled.body.get("steps").is_none());
        let opts: Vec<String> = serde_json::from_value(compiled.body["options"].clone()).unwrap();
        assert!(opts.iter().any(|o| o == "lora=none"));
        assert!(opts.iter().any(|o| o.starts_with("knots=")));
        assert!(opts.iter().any(|o| o == "keyframe-until=0.9"));
    }

    #[test]
    fn test_fasth3_anyflow2_pih3_and_controlnet_compile_safely() {
        let paths = mock_paths();
        let inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");

        // 1. FastH3 never double-stacks Turbo LoRA
        let mut proj = build_default_project(Some("FastH3".into()), Some("blank"), Some("16:9"));
        proj.shots[0].prompt = "Neon street".into();
        proj.pipeline.use_turbo_lora = true;
        proj.pipeline.turbo_engine = "fasth3".into();
        let c1 = compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        assert_eq!(c1.model, "fasth3_omniref_8step_pruned_int8_convrot.safetensors");
        assert_eq!(c1.body["steps"], json!(8));
        assert_eq!(c1.body["cfg"], json!(1.0));
        let o1: Vec<String> = serde_json::from_value(c1.body["options"].clone()).unwrap();
        assert!(o1.iter().any(|o| o == "lora=none"));

        // 2. AnyFlow2 4-step sets shift=12/3 + steps=4
        proj.pipeline.turbo_engine = "anyflow2".into();
        let c2 = compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        assert_eq!(c2.body["steps"], json!(4));
        assert_eq!(c2.body["sampler"], json!("euler"));
        let o2: Vec<String> = serde_json::from_value(c2.body["options"].clone()).unwrap();
        assert!(o2.iter().any(|o| o == "shift=12/3"));
        assert!(o2.iter().any(|o| o.contains("anyflow2_h3_")));

        // 3. Pi-H3 4-step DWD uses dwd-adapter + lora=none for <=15s, falls back for 25s windowed
        proj.pipeline.turbo_engine = "pih3_4step".into();
        let c3 = compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        assert_eq!(c3.body["steps"], json!(4));
        let o3: Vec<String> = serde_json::from_value(c3.body["options"].clone()).unwrap();
        assert!(o3.iter().any(|o| o.starts_with("dwd-adapter=pi_h3_1_5_4step")));
        assert!(o3.iter().any(|o| o == "lora=none"));

        proj.shots[0].duration_sec = 25.0;
        let c3_long = compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        let o3l: Vec<String> = serde_json::from_value(c3_long.body["options"].clone()).unwrap();
        assert!(!o3l.iter().any(|o| o.starts_with("dwd-adapter=")));
        assert!(o3l.iter().any(|o| o == "window-frames=124"));

        // 4. ControlNet + Latent 3D（TELA 禁止 ControlNet 与两阶段 :denoise= 组合，应自动降级为纯放大 :x2）
        std::fs::create_dir_all(paths.projects_dir.join("p_cn")).unwrap();
        let cn_img = paths.projects_dir.join("p_cn/depth.png");
        std::fs::write(&cn_img, b"fake").unwrap();
        proj.shots[0].duration_sec = 5.0;
        proj.pipeline.turbo_engine = "auto".into();
        proj.pipeline.latent_upscaler = "h3_3d".into();
        proj.pipeline.spectral_mode = "on".into();
        proj.shots[0].control_rel_path = Some("projects/p_cn/depth.png".into());
        proj.shots[0].control_strength = 0.9;
        let c4 = compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        let o4: Vec<String> = serde_json::from_value(c4.body["options"].clone()).unwrap();
        assert!(o4.iter().any(|o| o.starts_with("controlnet=minimax_h3_fun_controlnet")));
        assert!(o4.iter().any(|o| o.starts_with("control=")));
        assert!(o4.iter().any(|o| o == "latent-upscaler=minimax_h3_latent_upscaler_3d_v1_bf16.safetensors:x2"));
        assert!(!o4.iter().any(|o| o.contains("latent-upscaler=") && o.contains("denoise=")));
        assert!(!o4.iter().any(|o| o.starts_with("spectral=")));

        // ControlNet + DWD + Latent 3D：纯放大 :x2 也不兼容 DWD，应自动跳过 latent-upscaler
        proj.pipeline.turbo_engine = "pih3_4step".into();
        let c4_dwd =
            compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        let o4d: Vec<String> = serde_json::from_value(c4_dwd.body["options"].clone()).unwrap();
        assert!(o4d.iter().any(|o| o.starts_with("dwd-adapter=")));
        assert!(!o4d.iter().any(|o| o.starts_with("latent-upscaler=")));
        let _ = std::fs::remove_file(&cn_img);
    }

    #[test]
    fn test_latent_upscaler_guards_pixel_upscaler_remake_and_facefix() {
        let paths = mock_paths();
        let mut inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");
        inv.has_relayvsr = true;

        // 1. 像素超分开启时抑制 latent-upscaler
        let mut proj = build_default_project(Some("Guards".into()), Some("blank"), Some("16:9"));
        proj.shots[0].prompt = "Mountain lake sunrise".into();
        proj.pipeline.latent_upscaler = "h3_3d".into();
        proj.pipeline.upscaler = "relayvsr".into();
        let c1 = compile_shot_video_request(&paths, &proj, 0, &inv, "int8", None, None).unwrap();
        let o1: Vec<String> = serde_json::from_value(c1.body["options"].clone()).unwrap();
        assert!(o1.iter().any(|o| o == "upscaler=relayvsr"));
        assert!(!o1.iter().any(|o| o.starts_with("latent-upscaler=")));

        // 2. Viggle Remake 开启时抑制 latent-upscaler
        proj.pipeline.upscaler = "none".into();
        proj.shots[0].mode = "v2v".into();
        proj.shots[0].remake_enabled = true;
        proj.shots[0].remake_mode = "edit".into();
        let c2 = compile_shot_video_request(
            &paths,
            &proj,
            0,
            &inv,
            "int8",
            None,
            Some("L:/src.mp4"),
        )
        .unwrap();
        let o2: Vec<String> = serde_json::from_value(c2.body["options"].clone()).unwrap();
        assert!(!o2.iter().any(|o| o.starts_with("latent-upscaler=")));

        // 3. Mask + Facefix 开启时抑制 latent-upscaler
        std::fs::create_dir_all(paths.projects_dir.join("p_ff")).unwrap();
        let mask = paths.projects_dir.join("p_ff/mask.png");
        std::fs::write(&mask, b"fake").unwrap();
        proj.shots[0].remake_enabled = false;
        proj.shots[0].mask_rel_path = Some("projects/p_ff/mask.png".into());
        proj.shots[0].facefix = true;
        let c3 = compile_shot_video_request(
            &paths,
            &proj,
            0,
            &inv,
            "int8",
            None,
            Some("L:/src.mp4"),
        )
        .unwrap();
        let o3: Vec<String> = serde_json::from_value(c3.body["options"].clone()).unwrap();
        assert!(o3.iter().any(|o| o == "facefix=on"));
        assert!(!o3.iter().any(|o| o.starts_with("latent-upscaler=")));
        let _ = std::fs::remove_file(&mask);
    }

    #[test]
    fn test_dub_mode_and_extend_audio_guards() {
        let paths = mock_paths();
        let mut inv = mock_inventory("minimax_h3_ref2va_pruned_int8_convrot.safetensors");
        inv.has_relayvsr = true;

        // 1. dubMode + remakeEnabled 互斥报错
        let mut proj = build_default_project(Some("Dub".into()), Some("blank"), Some("16:9"));
        proj.shots[0].mode = "v2v".into();
        proj.shots[0].dub_mode = true;
        proj.shots[0].remake_enabled = true;
        assert!(compile_shot_video_request(
            &paths,
            &proj,
            0,
            &inv,
            "int8",
            None,
            Some("L:/src.mp4")
        )
        .is_err());

        // 2. dubMode 强制 audio=generate，并抑制 upscaler / latent-upscaler / mask / dwd-adapter
        std::fs::create_dir_all(paths.projects_dir.join("p_dub")).unwrap();
        let mask = paths.projects_dir.join("p_dub/mask.png");
        std::fs::write(&mask, b"fake").unwrap();
        proj.shots[0].remake_enabled = false;
        proj.shots[0].audio_override = true;
        proj.shots[0].audio_mode = "mute".into();
        proj.shots[0].mask_rel_path = Some("projects/p_dub/mask.png".into());
        proj.shots[0].facefix = true;
        proj.pipeline.upscaler = "relayvsr".into();
        proj.pipeline.latent_upscaler = "h3_3d".into();
        proj.pipeline.use_turbo_lora = true;
        proj.pipeline.turbo_engine = "pih3_4step".into();
        let c_dub = compile_shot_video_request(
            &paths,
            &proj,
            0,
            &inv,
            "int8",
            None,
            Some("L:/src.mp4"),
        )
        .unwrap();
        assert_eq!(c_dub.body["audio"], json!("generate"));
        let o_dub: Vec<String> = serde_json::from_value(c_dub.body["options"].clone()).unwrap();
        assert!(o_dub.iter().any(|o| o == "dub=L:/src.mp4"));
        assert!(!o_dub.iter().any(|o| o.starts_with("upscaler=")));
        assert!(!o_dub.iter().any(|o| o.starts_with("latent-upscaler=")));
        assert!(!o_dub.iter().any(|o| o.starts_with("mask=")));
        assert!(!o_dub.iter().any(|o| o.starts_with("canvas=")));
        assert!(!o_dub.iter().any(|o| o == "facefix=on"));
        assert!(!o_dub.iter().any(|o| o.starts_with("dwd-adapter=")));
        let _ = std::fs::remove_file(&mask);

        // 3. extend + audio=source (forced) 自动转为 audio=generate
        let mut proj2 = build_default_project(Some("Ext".into()), Some("comic_r2v"), Some("16:9"));
        proj2.shots[1].mode = "v2v".into();
        proj2.shots[1].prompt = "Continue walking".into();
        proj2.shots[1].continuity_from_prev = true;
        proj2.shots[1].audio_override = true;
        proj2.shots[1].audio_mode = "source".into();
        let c_ext = compile_shot_video_request(
            &paths,
            &proj2,
            1,
            &inv,
            "int8",
            Some("L:/prev.mp4"),
            Some("L:/src.mp4"),
        )
        .unwrap();
        assert_eq!(c_ext.body["audio"], json!("generate"));
        let o_ext: Vec<String> = serde_json::from_value(c_ext.body["options"].clone()).unwrap();
        assert!(o_ext.iter().any(|o| o.starts_with("extend=L:/prev.mp4:")));
    }
}
