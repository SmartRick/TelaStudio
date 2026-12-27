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
use crate::tela::doctor::{validate_upscaler_ready, ModelInventory};

/// 当 CFG > 1.0 且用户未填写负向提示词时自动补齐的默认画质保护负向词（TELA 强制要求 --cfg > 1.0 必传非空 --prompt-neg）
pub const DEFAULT_NEGATIVE_PROMPT: &str =
    "blurry, deformed, distorted, low quality, jitter, flicker, watermark, text, artifacts";

/// MiniMax-H3 官方 17k + 5 帧对齐
pub fn snap_minimax_frames(duration_sec: f64, fps: u32) -> u32 {
    let sec = duration_sec.clamp(0.5, 20.0);
    let rate = fps.max(1) as f64;
    let n = (sec * rate).round().max(5.0) as u32;
    let rem = (5 + 17 - (n % 17)) % 17;
    (n + rem).min(515)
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

/// 32 倍数 MP 静帧画布尺寸计算（支持 1K / 2K / 4K 海报级最高 4.5 MP）
pub fn compute_image_dimensions(
    aspect_ratio: &str,
    megapixels: f64,
    custom_w: u32,
    custom_h: u32,
) -> (u32, u32) {
    compute_dimensions_with_cap(aspect_ratio, megapixels, 0.5, 4.5, custom_w, custom_h)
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
        abs_images.push(abs_str(paths, rel)?);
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

    let has_refmod = shot
        .refmod_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some();

    if shot.remake_enabled {
        if abs_videos.len() != 1 {
            return Err(AppError::msg(
                "人物换装/重制模式需要且仅能提供 1 段源视频（请在左侧导入源视频）",
            ));
        }
        if abs_images.is_empty() && !has_refmod {
            return Err(AppError::msg(
                "人物换装/重制模式至少需要 1 张角色参考图、定锚图或角色固定卡",
            ));
        }
    }

    let needs_ref2va = shot.mode == "r2v"
        || shot.mode == "v2v"
        || shot.mode == "rv2v"
        || !abs_images.is_empty()
        || !abs_videos.is_empty()
        || !abs_audios.is_empty()
        || shot.remake_enabled
        || shot.dub_mode
        || has_refmod
        || (shot.continuity_from_prev && prev_take_abs_path.is_some());

    let model = if needs_ref2va {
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

    let is_ref2va_model = model.to_ascii_lowercase().contains("ref2va");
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

    // Turbo LoRA 自动匹配（Pika Flex Ref2VA 为 6 步 + lcm，FL2V Turbo 为 8 步 + euler）
    // 4-bit 量化主模型强制使用 :branch，INT8/BF16 使用 :fold（零运行时开销）
    if project.pipeline.use_turbo_lora {
        let turbo_lora = if is_ref2va_model {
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
            if project.pipeline.preset == "turbo_draft" {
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

    // 用户自定义分镜 LoRA
    for l in &shot.loras {
        if l.active && !l.name.trim().is_empty() {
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

    // 关闭 Turbo LoRA 且无附加 LoRA 时显式传 lora=none，防止服务端 default.txt 的 LoRA 意外叠加
    if !applied_any_lora {
        options.push("lora=none".to_string());
    }

    let has_windowing = project.pipeline.window_frames > 0;

    // 局部重绘蒙版与人脸修复（TELA --mask 必须配套 --canvas）
    let mut has_mask = false;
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
            // TELA 要求 --facefix 不得与 --remake / --first-frame / --last-frame / --pins 同时开启
            if shot.facefix && !shot.remake_enabled && !has_first_or_last_frame {
                options.push("facefix=on".to_string());
            }
            has_mask = true;
        }
    }

    // 无损 AI 配音：映射原生 --dub
    let mut has_dub = false;
    if shot.dub_mode {
        let dub_src = source_video_abs_path
            .map(str::to_string)
            .or_else(|| abs_videos.first().cloned());
        if let Some(src) = dub_src {
            options.push(format!("dub={src}"));
            has_dub = true;
        }
    }

    // 顺延续写：映射原生 --extend（不得与 --dub / --mask 同时使用）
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
            has_extend = true;
        }
    }

    // CFG 与负向提示词：
    // 1) Turbo LoRA 或滑窗模式强制 cfg=1.0（TELA 禁止 windowed render + cfg > 1.0）
    // 2) cfg > 1.0 时 TELA 强制要求非空 prompt_neg，若用户留空则自动注入默认画质保护负向词
    let effective_cfg = if project.pipeline.use_turbo_lora || has_windowing {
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

    // 多窗长视频：禁用多步采样器避免窗口融合冲突
    if has_windowing {
        if is_multistep_sampler(effective_sampler) {
            effective_sampler = "euler";
        }
        obj.insert("window_frames".into(), json!(project.pipeline.window_frames));
        if project.pipeline.window_overlap > 0 {
            obj.insert(
                "window_overlap".into(),
                json!(project.pipeline.window_overlap),
            );
        }
    }

    // 光谱追踪加速：TELA 禁止与 extend / dub / remake / mask / window_frames 组合
    let spectral_requested =
        project.pipeline.spectral_mode == "on" || project.pipeline.spectral_mode == "speed";
    let can_use_spectral =
        spectral_requested && !has_windowing && !has_extend && !has_dub && !has_mask && !shot.remake_enabled;
    if can_use_spectral {
        if !supports_spectral_sampler(effective_sampler) {
            effective_sampler = "euler";
        }
        options.push(format!("spectral={}", project.pipeline.spectral_mode));
    }

    if effective_steps > 0 {
        obj.insert("steps".into(), json!(effective_steps));
    }
    obj.insert("sampler".into(), json!(effective_sampler));

    // 步数缓存：liteca 需确定性 ODE 采样器且 >= 10 步；滑窗模式不开启
    if !has_windowing && project.pipeline.step_cache != "off" && !project.pipeline.step_cache.is_empty() {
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

    // 联动超分器：RelayVSR / SeedVR2（前置校验权重已就绪，避免渲染完 Stage A 才报错）
    if project.pipeline.upscaler != "none" && !project.pipeline.upscaler.is_empty() {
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
            has_viggle_remake: false,
            has_fasth3: false,
            has_controlnet: false,
            has_pih3: false,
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
            default_ref2va_turbo: Some("pika_h3_flex_ref2va_v1_bf16.safetensors".into()),
            default_fl2va_turbo: None,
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
        assert_eq!(w4k % 32, 0);
        assert_eq!(h4k % 32, 0);
        assert!(w4k > w2k && h4k > h2k);
        assert!(w4k >= 2560);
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
}
