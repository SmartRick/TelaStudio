//! 快速创作工作坊（Quick Studio Lab）后端：
//! 支持新手一屏快速出片（视频生成 / 原生静帧生图与修图 / 独立 2x 超清放大），
//! 全部资产落盘至 outputs/quick/（零 base64），支持历史记录清理与一键转入导演台精剪。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::media::ffmpeg;
use crate::media::server::LocalMediaServer;
use crate::paths::{AppConfig, AppPaths};
use crate::project::store::{self, now_ms};
use crate::project::types::{DirectorAsset, DirectorMediaRef, DirectorProject, DirectorShotTake};
use crate::tela::client::{
    extract_tela_error, is_ledger_gate_bug, run_tela_cli_render, translate_common_error,
    JobProgressEvent, RenderController,
};
use crate::tela::compiler::{
    compute_canvas_dimensions, compute_image_dimensions, is_4bit_model, snap_minimax_frames,
    DEFAULT_NEGATIVE_PROMPT,
};
use crate::tela::doctor::{pick_best_image_model, scan_model_inventory, validate_upscaler_ready};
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickVideoRequest {
    pub prompt: String,
    pub aspect_ratio: String,
    pub duration_sec: f64,
    pub preset: String, // "turbo_draft" | "spectral_fast" | "standard" | "master_vsr"
    pub audio_mode: String, // "generate" | "mute"
    #[serde(default)]
    pub first_frame_path: Option<String>,
    #[serde(default)]
    pub last_frame_path: Option<String>,
    #[serde(default)]
    pub ref_image_paths: Vec<String>,
    #[serde(default)]
    pub seed: Option<i64>,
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
    #[serde(default)]
    pub snapback: Option<bool>,
    #[serde(default)]
    pub seed: Option<i64>,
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

#[allow(clippy::too_many_arguments)]
pub async fn run_quick_video(
    app: &AppHandle,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    req: QuickVideoRequest,
) -> AppResult<QuickOutputItem> {
    if req.prompt.trim().is_empty() {
        return Err(AppError::msg("请输入视频画面描述"));
    }
    let inv = scan_model_inventory(paths, cfg);
    let use_ref2va = !req.ref_image_paths.is_empty();
    let model = if use_ref2va {
        inv.default_ref2va
            .clone()
            .or_else(|| inv.default_fl2va.clone())
    } else {
        inv.default_fl2va
            .clone()
            .or_else(|| inv.default_ref2va.clone())
    }
    .ok_or_else(|| AppError::msg("未找到可用的视频主模型，请先在「模型中心」安装或关联"))?;

    let is_ref2va = model.to_ascii_lowercase().contains("ref2va");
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

    if let Some(ff) = req.first_frame_path.as_deref().filter(|s| !s.trim().is_empty()) {
        let p = resolve_input_path(paths, ff)?;
        obj.insert("first_frame".into(), json!(p.to_string_lossy().to_string()));
    }
    if let Some(lf) = req.last_frame_path.as_deref().filter(|s| !s.trim().is_empty()) {
        let p = resolve_input_path(paths, lf)?;
        obj.insert("last_frame".into(), json!(p.to_string_lossy().to_string()));
    }
    if !req.ref_image_paths.is_empty() {
        let mut refs = Vec::new();
        for rp in req.ref_image_paths.iter().take(6) {
            let p = resolve_input_path(paths, rp)?;
            refs.push(p.to_string_lossy().to_string());
        }
        obj.insert("images".into(), json!(refs));
    }

    let use_branch_lora = is_4bit_model(&model, &cfg.quant_profile);
    let mut options: Vec<String> = Vec::new();
    match req.preset.as_str() {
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
            let valid_up = validate_upscaler_ready(&inv, "relayvsr")?;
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
            let turbo = if is_ref2va {
                inv.default_ref2va_turbo.clone()
            } else {
                inv.default_fl2va_turbo.clone()
            };
            obj.insert("cfg".into(), json!(1.0));
            if let Some(lora) = turbo {
                let is_8step = lora.to_ascii_lowercase().contains("8step");
                obj.insert("steps".into(), json!(if is_8step { 8 } else { 6 }));
                obj.insert("sampler".into(), json!(if is_8step { "euler" } else { "lcm" }));
                let mode = if use_branch_lora { "branch" } else { "fold" };
                options.push(format!("lora={lora}:1.00:{mode}"));
            } else {
                obj.insert("steps".into(), json!(16));
                obj.insert("sampler".into(), json!("euler"));
                options.push("lora=none".into());
            }
        }
    }
    if !options.is_empty() {
        obj.insert("options".into(), json!(options));
    }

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
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_quick_upscale(
    app: &AppHandle,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    source_path: &str,
    upscaler: &str,
) -> AppResult<QuickOutputItem> {
    let src_abs = resolve_input_path(paths, source_path)?;
    // 先校验目标超分引擎及配套 VAE 是否完整安装，避免复制大文件或触发服务端误报 prompt 缺失
    let inv = scan_model_inventory(paths, cfg);
    let up_name = validate_upscaler_ready(&inv, upscaler)?;

    // 拷贝一份轻量副本到 outputs/quick/sources 以便在前端 A/B 卷帘对比；若提交/渲染失败立即回收
    let src_dir = quick_dir(paths).join("sources");
    fs::create_dir_all(&src_dir)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let ext = src_abs
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("mp4");
    let copied_src = src_dir.join(format!("src_{uid}.{ext}"));
    fs::copy(&src_abs, &copied_src)?;
    let src_rel = paths.to_rel_path(&copied_src);

    let body = json!({
        "videos": [src_abs.to_string_lossy().to_string()],
        "options": [format!("upscaler={up_name}")],
        "pix_fmt": "yuv420p"
    });
    let file_label = src_abs
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("本地视频")
        .to_string();

    let res = submit_quick_video_job(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        "upscale",
        &format!("2x 超清 · {file_label}"),
        &body,
        src_rel,
        None,
        Some(format!("upscale:{up_name}")),
        Some(up_name.clone()),
        "2x 超清增强",
    )
    .await;
    if res.is_err() {
        let _ = fs::remove_file(&copied_src);
    }
    res
}

#[allow(clippy::too_many_arguments)]
async fn submit_quick_video_job(
    app: &AppHandle,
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
) -> AppResult<QuickOutputItem> {
    let (port, api_key) = supervisor.ensure_started(cfg).await?;
    let http = supervisor.http();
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
        let friendly = extract_tela_error(&txt);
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

    let created: Value = serde_json::from_str(&txt)?;
    let job_id = created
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

    let status_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
    let preview_endpoint = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/preview");
    let preview_file = paths.live_preview_dir.join(format!("{job_id}.png"));
    let preview_rel = format!("data/live_preview/{job_id}.png");

    let mut last_preview_seq = 0u64;
    let final_wall_ms: Option<f64>;
    let mut use_cli_fallback = false;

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

            if is_ledger_gate_bug(&err_msg) {
                use_cli_fallback = true;
                final_wall_ms = None;
                break;
            }

            let friendly = translate_common_error(&err_msg);
            controller.set_active_job(None).await;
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
            id: item_id,
            kind: kind.to_string(),
            prompt: prompt_label.to_string(),
            rel_path,
            thumb_rel_path: thumb_rel,
            source_rel_path,
            width: probed.as_ref().map(|p| p.width),
            height: probed.as_ref().map(|p| p.height),
            duration_sec: probed.as_ref().map(|p| p.duration_sec),
            preset,
            model: model_name,
            seed,
            wall_ms: resolved_wall_ms,
            created_at: now_ms(),
        },
    )?;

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
    app: &AppHandle,
    paths: &AppPaths,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    req: QuickImageRequest,
) -> AppResult<QuickOutputItem> {
    if req.prompt.trim().is_empty() {
        return Err(AppError::msg("请输入图像描述提示词"));
    }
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
    let selected_model = pick_best_image_model(&inv, is_edit)
        .ok_or_else(|| AppError::msg("未找到可用的生图/视频主模型，请先在「模型中心」安装核心权重"))?;

    let (port, api_key) = supervisor.ensure_started(cfg).await?;
    let http = supervisor.http();

    let (w, h) = compute_image_dimensions(&req.aspect_ratio, req.megapixels.clamp(0.5, 4.0), 1024, 1024);
    let endpoint = if is_edit {
        format!("http://127.0.0.1:{port}/v1/images/edits")
    } else {
        format!("http://127.0.0.1:{port}/v1/images/generations")
    };

    let mut source_rel_path: Option<String> = None;
    let mut copied_src_abs: Option<PathBuf> = None;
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
    obj.insert("options".into(), json!(options));

    let item_id = format!("qi_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let shot_title = if is_edit { "快速创作修图" } else { "快速创作出图" };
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

    let started = std::time::Instant::now();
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

    let used_model = if !st.is_success() && is_ledger_gate_bug(&txt) {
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
            rel_path,
            thumb_rel_path: None,
            source_rel_path,
            width: Some(w),
            height: Some(h),
            duration_sec: None,
            preset: Some(req.mode),
            model: used_model,
            seed: req.seed,
            wall_ms: Some(wall_ms),
            created_at: now_ms(),
        },
    )?;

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

    if item.kind == "image" {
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
            shot.duration_sec = item.duration_sec.unwrap_or(5.0).clamp(1.0, 15.0);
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
