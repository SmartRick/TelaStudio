//! TELA HTTP / SSE 渲染客户端（视频分镜、独立超分、工作坊生图/修图、RefMod 角色卡）

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;
use uuid::Uuid;

pub struct RenderController {
    cancelled: AtomicBool,
    active_job_id: Mutex<Option<String>>,
}

impl RenderController {
    pub fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            active_job_id: Mutex::new(None),
        }
    }

    pub async fn begin_run(&self) {
        self.cancelled.store(false, Ordering::SeqCst);
        *self.active_job_id.lock().await = None;
    }

    pub async fn set_active_job(&self, job_id: Option<String>) {
        *self.active_job_id.lock().await = job_id;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancel(&self) -> Option<String> {
        self.cancelled.store(true, Ordering::SeqCst);
        self.active_job_id.lock().await.clone()
    }
}

use crate::error::{AppError, AppResult};
use crate::media::ffmpeg;
use crate::media::server::LocalMediaServer;
use crate::paths::{AppConfig, AppPaths};
use crate::project::store::{self, now_ms};
use crate::project::types::{DirectorMediaRef, DirectorProject, DirectorShotTake};
use crate::tela::compiler::compile_shot_video_request;
use crate::tela::doctor::{pick_best_image_model, scan_model_inventory, validate_upscaler_ready};
use crate::tela::job_object::WinJobObject;
use crate::tela::supervisor::TelaSupervisor;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgressEvent {
    pub job_id: String,
    pub project_id: String,
    pub shot_id: String,
    pub shot_title: String,
    pub status: String, // "queued" | "in_progress" | "saving" | "completed" | "failed"
    pub progress: u32,
    pub phase_label: String,
    pub elapsed_s: f64,
    pub preview_url: Option<String>,
    pub preview_seq: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopImageRequest {
    pub project_id: String,
    pub mode: String, // "generate" | "edit"
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub source_rel_path: Option<String>,
    #[serde(default)]
    pub mask_rel_path: Option<String>,
    #[serde(default)]
    pub mask_feather: Option<u32>,
    #[serde(default)]
    pub denoise: Option<f64>,
    #[serde(default)]
    pub snapback: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopImageResponse {
    pub media: DirectorMediaRef,
    pub url: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
}

#[allow(clippy::too_many_arguments)]
pub async fn render_director_shot(
    app: &AppHandle,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    project_id: &str,
    shot_id: &str,
) -> AppResult<DirectorProject> {
    let project = store::get_project(paths, project_id)?;
    let shot_idx = project
        .shots
        .iter()
        .position(|s| s.id == shot_id)
        .ok_or_else(|| AppError::msg("未找到目标分镜"))?;
    let shot = &project.shots[shot_idx];
    let shot_title = shot.title.clone();

    // 若开启「衔接上一镜续写」，查找上一镜当前激活 Take 的绝对路径
    let prev_take_abs = if shot.continuity_from_prev && shot_idx > 0 {
        let prev = &project.shots[shot_idx - 1];
        let active_take = prev
            .active_take_id
            .as_deref()
            .and_then(|aid| prev.takes.iter().find(|t| t.id == aid))
            .or_else(|| prev.takes.first());
        active_take.and_then(|t| paths.resolve_safe_rel_path(&t.rel_path).ok())
    } else {
        None
    };

    // 若为 V2V / RV2V / 无损配音且存在源时间轴切片区间，则按需使用源视频（必要时切片到临时目录）
    let mut temp_slice_path: Option<PathBuf> = None;
    let source_video_abs: Option<PathBuf> =
        if (shot.mode == "v2v" || shot.mode == "rv2v" || shot.dub_mode)
            && !project.source_timeline.clips.is_empty()
        {
            let clip = &project.source_timeline.clips[0];
            let clip_abs = paths.resolve_safe_rel_path(&clip.rel_path)?;
            if let (Some(st), Some(ed)) = (shot.source_start_sec, shot.source_end_sec) {
                if ed - st >= 0.3 && (st > 0.05 || (clip.duration_sec - ed) > 0.05) {
                    let sliced = paths
                        .cache_dir
                        .join(format!("slice_{}.mp4", &Uuid::new_v4().simple().to_string()[..10]));
                    ffmpeg::slice_video(paths, &clip_abs, st, ed, &sliced).await?;
                    temp_slice_path = Some(sliced.clone());
                    Some(sliced)
                } else {
                    Some(clip_abs)
                }
            } else {
                Some(clip_abs)
            }
        } else {
            None
        };

    let inv = scan_model_inventory(paths, cfg);
    let compiled = compile_shot_video_request(
        paths,
        &project,
        shot_idx,
        &inv,
        &cfg.quant_profile,
        prev_take_abs.as_deref().and_then(|p| p.to_str()),
        source_video_abs.as_deref().and_then(|p| p.to_str()),
    )?;

    let (port, api_key) = supervisor.ensure_started(cfg).await?;
    let result = submit_and_collect_video_job(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        port,
        &api_key,
        project_id,
        shot_id,
        &shot_title,
        &compiled.body,
        Some(compiled.seed),
        Some(project.pipeline.preset.clone()),
        Some(compiled.model.clone()),
    )
    .await;

    if let Some(tmp) = temp_slice_path {
        let _ = tokio::fs::remove_file(tmp).await;
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub async fn upscale_shot_take(
    app: &AppHandle,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    project_id: &str,
    shot_id: &str,
    take_id: &str,
    upscaler: &str,
) -> AppResult<DirectorProject> {
    let project = store::get_project(paths, project_id)?;
    let shot = project
        .shots
        .iter()
        .find(|s| s.id == shot_id)
        .ok_or_else(|| AppError::msg("未找到目标分镜"))?;
    let take = shot
        .takes
        .iter()
        .find(|t| t.id == take_id)
        .ok_or_else(|| AppError::msg("未找到目标成片"))?;

    let src_abs = paths.resolve_safe_rel_path(&take.rel_path)?;
    if !src_abs.exists() {
        return Err(AppError::msg("待超分的成片文件不存在"));
    }
    let inv = scan_model_inventory(paths, cfg);
    let up_name = validate_upscaler_ready(&inv, upscaler)?;

    let body = json!({
        "videos": [src_abs.to_string_lossy().to_string()],
        "options": [format!("upscaler={up_name}")],
        "pix_fmt": "yuv420p"
    });

    let (port, api_key) = supervisor.ensure_started(cfg).await?;
    submit_and_collect_video_job(
        app,
        paths,
        media_server,
        supervisor,
        controller,
        cfg,
        port,
        &api_key,
        project_id,
        shot_id,
        &format!("{} · 2x 超清", shot.title),
        &body,
        take.seed,
        Some(format!("upscale:{up_name}")),
        Some(up_name.to_string()),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn submit_and_collect_video_job(
    app: &AppHandle,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    port: u16,
    api_key: &str,
    project_id: &str,
    shot_id: &str,
    shot_title: &str,
    body: &Value,
    seed: Option<i64>,
    preset: Option<String>,
    model_name: Option<String>,
) -> AppResult<DirectorProject> {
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

    let status = resp.status();
    let resp_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let friendly = extract_tela_error(&resp_text);
        let _ = app.emit(
            "tela://job-progress",
            JobProgressEvent {
                job_id: String::new(),
                project_id: project_id.to_string(),
                shot_id: shot_id.to_string(),
                shot_title: shot_title.to_string(),
                status: "failed".to_string(),
                progress: 0,
                phase_label: "提交失败".to_string(),
                elapsed_s: 0.0,
                preview_url: None,
                preview_seq: 0,
                error: Some(friendly.clone()),
            },
        );
        return Err(AppError::msg(friendly));
    }

    let created: Value = serde_json::from_str(&resp_text)?;
    let job_id = created
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::msg("引擎未返回有效任务 ID"))?
        .to_string();
    controller.set_active_job(Some(job_id.clone())).await;

    let _ = app.emit(
        "tela://job-progress",
        JobProgressEvent {
            job_id: job_id.clone(),
            project_id: project_id.to_string(),
            shot_id: shot_id.to_string(),
            shot_title: shot_title.to_string(),
            status: "queued".to_string(),
            progress: 1,
            phase_label: "已进入队列，正在准备权重...".to_string(),
            elapsed_s: 0.0,
            preview_url: None,
            preview_seq: 0,
            error: None,
        },
    );

    // 轮询任务状态 + 拉取实时 TAE 预览（同时兼容所有 tela serve 版本，稳定不丢状态）
    let status_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
    let preview_endpoint = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/preview");
    let preview_file = paths.live_preview_dir.join(format!("{job_id}.png"));
    let preview_rel = format!("data/live_preview/{job_id}.png");

    let mut last_preview_seq: u64 = 0;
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
                    job_id: job_id.clone(),
                    project_id: project_id.to_string(),
                    shot_id: shot_id.to_string(),
                    shot_title: shot_title.to_string(),
                    status: "cancelled".to_string(),
                    progress: 0,
                    phase_label: "已停止生成".to_string(),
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
            controller.set_active_job(None).await;
            return Err(AppError::msg("查询渲染进度失败，请检查引擎状态"));
        }
        let info: Value = poll.json().await?;
        let st = info
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("in_progress");
        let progress = info.get("progress").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let elapsed_s = info.get("elapsed_s").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let preview_avail = info
            .get("preview_available")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let preview_seq = info.get("preview_seq").and_then(|v| v.as_u64()).unwrap_or(0);

        let mut preview_url: Option<String> = None;
        if preview_avail && preview_seq > last_preview_seq && st == "in_progress" {
            if let Ok(p_resp) = http
                .get(&preview_endpoint)
                .header("Authorization", format!("Bearer {api_key}"))
                .send()
                .await
            {
                if p_resp.status().is_success() {
                    if let Ok(bytes) = p_resp.bytes().await {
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
        } else if last_preview_seq > 0 && st == "in_progress" {
            preview_url = Some(format!(
                "{}&seq={}",
                media_server.media_url(&preview_rel),
                last_preview_seq
            ));
        }

        if st == "failed" {
            let err_msg = info
                .pointer("/error/message")
                .and_then(|v| v.as_str())
                .unwrap_or("渲染失败")
                .to_string();
            let _ = tokio::fs::remove_file(&preview_file).await;
            let del_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
            let _ = http
                .delete(&del_url)
                .header("Authorization", format!("Bearer {api_key}"))
                .send()
                .await;

            // TELA v0.6.1 serve 模式加载参考图/参考视频时存在上游 shared ledger gate 锁升级缺陷，
            // 自动无缝切换为直连 `tela render` 推理（先释放常驻显存，杜绝显存冲突）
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
                    job_id: job_id.clone(),
                    project_id: project_id.to_string(),
                    shot_id: shot_id.to_string(),
                    shot_title: shot_title.to_string(),
                    status: "failed".to_string(),
                    progress,
                    phase_label: "渲染失败".to_string(),
                    elapsed_s,
                    preview_url: None,
                    preview_seq: last_preview_seq,
                    error: Some(friendly.clone()),
                },
            );
            return Err(AppError::msg(friendly));
        }

        if st == "completed" {
            final_wall_ms = info.pointer("/tela/wall_ms").and_then(|v| v.as_f64());
            break;
        }

        let phase_label = if st == "queued" {
            "队列等待中...".to_string()
        } else if progress < 12 {
            "文本与素材编码中...".to_string()
        } else if progress < 92 {
            format!("视频与原生音频生成中 ({progress}%)")
        } else {
            "正在解码并封装成片...".to_string()
        };

        let _ = app.emit(
            "tela://job-progress",
            JobProgressEvent {
                job_id: job_id.clone(),
                project_id: project_id.to_string(),
                shot_id: shot_id.to_string(),
                shot_title: shot_title.to_string(),
                status: st.to_string(),
                progress,
                phase_label,
                elapsed_s,
                preview_url,
                preview_seq: last_preview_seq,
                error: None,
            },
        );
    }

    // 清理临时预览帧
    let _ = tokio::fs::remove_file(&preview_file).await;

    // 准备成品 MP4 落盘路径
    let take_id = format!("take_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let proj_dir = store::project_dir(paths, project_id)?;
    let takes_dir = proj_dir.join("takes");
    let thumbs_dir = proj_dir.join("thumbs");
    tokio::fs::create_dir_all(&takes_dir).await?;
    tokio::fs::create_dir_all(&thumbs_dir).await?;
    let mp4_path = takes_dir.join(format!("{take_id}.mp4"));

    let resolved_wall_ms = if use_cli_fallback {
        match run_tela_cli_render(
            Some(app),
            paths,
            supervisor,
            Some(controller),
            cfg,
            body,
            &mp4_path,
            false,
            &job_id,
            project_id,
            shot_id,
            shot_title,
        )
        .await
        {
            Ok(wall_ms) => {
                controller.set_active_job(None).await;
                Some(wall_ms)
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&mp4_path).await;
                controller.set_active_job(None).await;
                let msg = err.to_string();
                let is_cancel = msg.contains("已取消");
                let _ = app.emit(
                    "tela://job-progress",
                    JobProgressEvent {
                        job_id: job_id.clone(),
                        project_id: project_id.to_string(),
                        shot_id: shot_id.to_string(),
                        shot_title: shot_title.to_string(),
                        status: if is_cancel { "cancelled" } else { "failed" }.to_string(),
                        progress: 0,
                        phase_label: if is_cancel { "已停止生成" } else { "渲染失败" }.to_string(),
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
        let _ = app.emit(
            "tela://job-progress",
            JobProgressEvent {
                job_id: job_id.clone(),
                project_id: project_id.to_string(),
                shot_id: shot_id.to_string(),
                shot_title: shot_title.to_string(),
                status: "saving".to_string(),
                progress: 98,
                phase_label: "保存成片并生成缩略图...".to_string(),
                elapsed_s: final_wall_ms.unwrap_or(0.0) / 1000.0,
                preview_url: None,
                preview_seq: last_preview_seq,
                error: None,
            },
        );

        let content_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/content");
        let dl = http
            .get(&content_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await?;
        if !dl.status().is_success() {
            controller.set_active_job(None).await;
            return Err(AppError::msg("下载生成成片失败"));
        }
        let mut out_file = tokio::fs::File::create(&mp4_path).await?;
        let mut stream = dl.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let data = chunk?;
            out_file.write_all(&data).await?;
        }
        out_file.flush().await?;
        drop(out_file);

        // 立即清理引擎侧临时文件
        let del_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
        let _ = http
            .delete(&del_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await;
        controller.set_active_job(None).await;
        final_wall_ms
    };

    let _ = app.emit(
        "tela://job-progress",
        JobProgressEvent {
            job_id: job_id.clone(),
            project_id: project_id.to_string(),
            shot_id: shot_id.to_string(),
            shot_title: shot_title.to_string(),
            status: "saving".to_string(),
            progress: 98,
            phase_label: "保存成片并生成缩略图...".to_string(),
            elapsed_s: resolved_wall_ms.unwrap_or(0.0) / 1000.0,
            preview_url: None,
            preview_seq: last_preview_seq,
            error: None,
        },
    );

    // FFprobe 获取精确元数据 + FFmpeg 生成缩略图
    let probed = ffmpeg::probe_video(paths, &mp4_path).await.ok();
    let thumb_path = thumbs_dir.join(format!("{take_id}.jpg"));
    let thumb_rel = if ffmpeg::generate_thumbnail(paths, &mp4_path, &thumb_path)
        .await
        .is_ok()
    {
        paths.to_rel_path(&thumb_path)
    } else {
        None
    };

    let mp4_rel = paths
        .to_rel_path(&mp4_path)
        .ok_or_else(|| AppError::msg("计算成片路径失败"))?;

    let take = DirectorShotTake {
        id: take_id,
        rel_path: mp4_rel,
        thumb_rel_path: thumb_rel,
        seed,
        preset,
        model: model_name,
        duration_sec: probed.as_ref().map(|p| p.duration_sec),
        width: probed.as_ref().map(|p| p.width),
        height: probed.as_ref().map(|p| p.height),
        wall_ms: resolved_wall_ms,
        created_at: now_ms(),
        starred: false,
    };

    let updated = store::register_take(paths, project_id, shot_id, take)?;

    let _ = app.emit(
        "tela://job-progress",
        JobProgressEvent {
            job_id,
            project_id: project_id.to_string(),
            shot_id: shot_id.to_string(),
            shot_title: shot_title.to_string(),
            status: "completed".to_string(),
            progress: 100,
            phase_label: "渲染完成".to_string(),
            elapsed_s: resolved_wall_ms.unwrap_or(0.0) / 1000.0,
            preview_url: None,
            preview_seq: last_preview_seq,
            error: None,
        },
    );

    Ok(updated)
}

/// 快速工作坊：直连 TELA `/v1/images/generations` 或 `/v1/images/edits`（response_format=url，零 base64）
pub async fn generate_workshop_image(
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    cfg: &AppConfig,
    req: WorkshopImageRequest,
) -> AppResult<WorkshopImageResponse> {
    if req.prompt.trim().is_empty() {
        return Err(AppError::msg("请填写图像描述提示词"));
    }
    let (port, api_key) = supervisor.ensure_started(cfg).await?;
    let http = supervisor.http();

    let w = ((req.width.max(256) as f64 / 32.0).round() as u32 * 32).max(256);
    let h = ((req.height.max(256) as f64 / 32.0).round() as u32 * 32).max(256);

    let is_edit = req.mode == "edit" && req.source_rel_path.is_some();
    let endpoint = if is_edit {
        format!("http://127.0.0.1:{port}/v1/images/edits")
    } else {
        format!("http://127.0.0.1:{port}/v1/images/generations")
    };

    let mut options: Vec<String> = vec!["lora=none".to_string()];
    let mut body = json!({
        "prompt": req.prompt.trim(),
        "size": format!("{w}x{h}"),
        "response_format": "url",
        "output_format": "png",
    });

    let obj = body.as_object_mut().unwrap();
    let inv = scan_model_inventory(paths, cfg);
    let resolved_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| pick_best_image_model(&inv, is_edit))
        .ok_or_else(|| AppError::msg("未找到可用的生图/视频主模型，请先前往「模型中心」安装核心权重"))?;
    obj.insert("model".into(), json!(resolved_model));
    if let Some(s) = req.seed {
        if s > 0 {
            obj.insert("seed".into(), json!(s));
        }
    }

    if let Some(src_rel) = req.source_rel_path.as_deref().filter(|s| !s.is_empty()) {
        let src_abs = paths.resolve_safe_rel_path(src_rel)?;
        if !src_abs.exists() {
            return Err(AppError::msg("参考图片文件不存在"));
        }
        if is_edit {
            obj.insert("image".into(), json!(src_abs.to_string_lossy().to_string()));
        } else {
            obj.insert("refs".into(), json!([src_abs.to_string_lossy().to_string()]));
        }
    }

    if let Some(mask_rel) = req.mask_rel_path.as_deref().filter(|s| !s.is_empty()) {
        let mask_abs = paths.resolve_safe_rel_path(mask_rel)?;
        if mask_abs.exists() {
            obj.insert("mask".into(), json!(mask_abs.to_string_lossy().to_string()));
            if let Some(f) = req.mask_feather {
                obj.insert("mask_feather".into(), json!(f.min(256)));
            }
            if let Some(d) = req.denoise {
                options.push(format!("denoise={:.2}", d.clamp(0.05, 1.0)));
            }
        }
    }
    let is_ideogram = resolved_model.to_ascii_lowercase().contains("ideogram");
    if is_ideogram {
        if let Some(snap) = req.snapback {
            options.push(format!("snapback={}", if snap { "on" } else { "off" }));
        }
    }
    obj.insert("options".into(), json!(options));

    let payload_bytes = serde_json::to_vec(&body)?;
    let resp = http
        .post(&endpoint)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .header("Content-Length", payload_bytes.len().to_string())
        .body(payload_bytes)
        .send()
        .await?;

    let st = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    let (png_bytes, used_model) = if !st.is_success() && is_ledger_gate_bug(&txt) {
        let tmp_png = paths.cache_dir.join(format!(
            "workshop_{}.png",
            &Uuid::new_v4().simple().to_string()[..10]
        ));
        let fallback_res = run_tela_cli_render(
            None,
            paths,
            supervisor,
            None,
            cfg,
            &body,
            &tmp_png,
            true,
            "workshop",
            &req.project_id,
            "workshop",
            "工作坊生图",
        )
        .await;
        if let Err(err) = fallback_res {
            let _ = tokio::fs::remove_file(&tmp_png).await;
            return Err(err);
        }
        let bytes = tokio::fs::read(&tmp_png).await?;
        let _ = tokio::fs::remove_file(&tmp_png).await;
        (bytes, resolved_model.clone())
    } else if !st.is_success() {
        return Err(AppError::msg(extract_tela_error(&txt)));
    } else {
        let val: Value = serde_json::from_str(&txt)?;
        let img_url = val
            .pointer("/data/0/url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::msg("引擎未返回生成图像地址"))?;
        let used_model = val
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let img_resp = http
            .get(img_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await?;
        if !img_resp.status().is_success() {
            return Err(AppError::msg("获取生成图像数据失败"));
        }
        let bytes = img_resp.bytes().await?.to_vec();
        (bytes, used_model)
    };
    let rel_path =
        store::save_raw_png_into_project(paths, &req.project_id, "assets", "workshop", &png_bytes)?;

    let url = media_server.media_url(&rel_path);
    Ok(WorkshopImageResponse {
        media: DirectorMediaRef {
            rel_path,
            original_name: Some("工作坊生成图.png".to_string()),
            width: Some(w),
            height: Some(h),
            duration_sec: None,
        },
        url,
        model: used_model,
        width: w,
        height: h,
    })
}

/// 一键制作 RefMod 角色固定卡（落盘到 TELA_MODELS/refmods/<name>.safetensors）
pub async fn create_refmod(
    paths: &AppPaths,
    cfg: &AppConfig,
    name: &str,
    ref_rel_paths: &[String],
    description: Option<&str>,
) -> AppResult<String> {
    let safe_name: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe_name.is_empty() {
        return Err(AppError::msg("角色卡名称请使用英文字母、数字或下划线"));
    }
    if ref_rel_paths.is_empty() {
        return Err(AppError::msg("请至少选择 1 张角色参考图"));
    }

    let tela_bin = paths.effective_tela_bin(cfg);
    let mut cmd = Command::new(&tela_bin);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.stdin(Stdio::null());
    cmd.arg("refmod");
    for rel in ref_rel_paths {
        let abs = paths.resolve_safe_rel_path(rel)?;
        if !abs.exists() {
            return Err(AppError::msg(format!("参考图不存在: {rel}")));
        }
        cmd.arg("--ref").arg(abs);
    }
    cmd.arg("-o").arg(&safe_name);
    cmd.arg("--name").arg(name.trim());
    if let Some(desc) = description.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.arg("--description").arg(desc);
    }
    for (k, v) in paths.build_tela_env(cfg, None) {
        cmd.env(k, v);
    }

    let out = cmd.output().await?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::msg(format!("制作角色卡失败: {}", err.trim())));
    }
    Ok(safe_name)
}

pub fn is_ledger_gate_bug(msg: &str) -> bool {
    msg.to_ascii_lowercase().contains("shared ledger gate")
}

/// 将 HTTP `/v1/videos` 或 `/v1/images/*` JSON 请求载荷转换为等效 `tela render` CLI 参数。
/// 用于绕过上游 TELA v0.6.1 `tela serve` 在加载参考素材时触发的 `cannot upgrade shared ledger gate` 缺陷。
pub fn build_cli_render_args(
    body: &Value,
    cfg: &AppConfig,
    out_path: &Path,
    is_image_output: bool,
    prompt_file: Option<&Path>,
    prompt_neg_file: Option<&Path>,
) -> Vec<String> {
    let mut args: Vec<String> = vec!["render".into(), "--offline".into(), "--preview".into(), "off".into()];

    if let Some(model) = body.get("model").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--checkpoint".into());
        args.push(model.trim().to_string());
    }
    if let Some(up) = body.get("upscaler").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--upscaler".into());
        args.push(up.trim().to_string());
    }

    if let Some(pf) = prompt_file {
        args.push("--prompt".into());
        args.push(format!("@{}", pf.to_string_lossy()));
    } else if let Some(prompt) = body.get("prompt").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        args.push("--prompt".into());
        args.push(prompt.to_string());
    }

    if let Some(nf) = prompt_neg_file {
        args.push("--prompt-neg".into());
        args.push(format!("@{}", nf.to_string_lossy()));
    } else if let Some(neg) = body.get("prompt_neg").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--prompt-neg".into());
        args.push(neg.to_string());
    }

    let w = body.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
    let h = body.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
    if w > 0 && h > 0 {
        args.push("--width".into());
        args.push(w.to_string());
        args.push("--height".into());
        args.push(h.to_string());
    } else if let Some(size) = body.get("size").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--size".into());
        args.push(size.trim().to_string());
    }

    if is_image_output {
        args.push("--frames".into());
        args.push("1".into());
    } else if let Some(frames) = body.get("frames").and_then(|v| v.as_u64()).filter(|&f| f > 0) {
        args.push("--frames".into());
        args.push(frames.to_string());
    }

    if let Some(seed) = body.get("seed").and_then(|v| v.as_i64()).filter(|&s| s >= 0) {
        args.push("--seed".into());
        args.push(seed.to_string());
    }
    if let Some(steps) = body.get("steps").and_then(|v| v.as_u64()).filter(|&s| s > 0) {
        args.push("--steps".into());
        args.push(steps.to_string());
    }
    if let Some(cfg_scale) = body.get("cfg").and_then(|v| v.as_f64()).filter(|&c| c > 0.0) {
        args.push("--cfg".into());
        args.push(format!("{cfg_scale:.3}"));
    }
    if let Some(sampler) = body.get("sampler").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--sampler".into());
        args.push(sampler.trim().to_string());
    }
    if !is_image_output {
        if let Some(pix_fmt) = body.get("pix_fmt").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            args.push("--pix-fmt".into());
            args.push(pix_fmt.trim().to_string());
        }
        if let Some(audio) = body.get("audio").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            args.push("--audio".into());
            args.push(audio.trim().to_string());
        }
    }

    if let Some(ff) = body.get("first_frame").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--first-frame".into());
        args.push(ff.to_string());
    }
    if let Some(lf) = body.get("last_frame").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--last-frame".into());
        args.push(lf.to_string());
    }

    // 图像编辑模式（image + 可选 mask）
    let mask_val = body.get("mask").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
    let has_canvas_opt = body
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .any(|s| s.to_ascii_lowercase().starts_with("canvas="))
        })
        .unwrap_or(false);

    if let Some(img) = body.get("image").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        if mask_val.is_some() && !has_canvas_opt {
            args.push("--canvas".into());
            args.push(img.to_string());
        } else {
            args.push("--ref".into());
            args.push(img.to_string());
        }
    }
    if let Some(mask_path) = mask_val {
        let mut spec = mask_path.to_string();
        if let Some(feather) = body.get("mask_feather").and_then(|v| v.as_u64()).filter(|&f| f > 0) {
            spec.push_str(&format!(":feather={feather}"));
        }
        args.push("--mask".into());
        args.push(spec);
    }

    // 参考图 / 参考视频 / 参考音频
    for key in ["refs", "images", "videos", "audios"] {
        if let Some(arr) = body.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(path) = item.as_str().filter(|s| !s.trim().is_empty()) {
                    args.push("--ref".into());
                    args.push(path.to_string());
                }
            }
        }
    }

    if body.get("remake").and_then(|v| v.as_bool()).unwrap_or(false) {
        args.push("--remake".into());
        args.push("on".into());
    }
    if let Some(pins) = body.get("pins").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        args.push("--pins".into());
        args.push(pins.to_string());
    }
    if let Some(wf) = body.get("window_frames").and_then(|v| v.as_u64()).filter(|&n| n > 0) {
        args.push("--window-frames".into());
        args.push(wf.to_string());
    }
    if let Some(wo) = body.get("window_overlap").and_then(|v| v.as_u64()).filter(|&n| n > 0) {
        args.push("--window-overlap".into());
        args.push(wo.to_string());
    }

    // 透传所有 key=value 原生选项
    if let Some(opts) = body.get("options").and_then(|v| v.as_array()) {
        for item in opts {
            if let Some(raw) = item.as_str() {
                if let Some((k, v)) = raw.split_once('=') {
                    let key = k.trim();
                    let val = v.trim();
                    if key.is_empty() {
                        continue;
                    }
                    if key.eq_ignore_ascii_case("facefix") {
                        if val.eq_ignore_ascii_case("on") || val == "1" || val.eq_ignore_ascii_case("true") {
                            args.push("--facefix".into());
                        }
                    } else {
                        args.push(format!("--{key}"));
                        args.push(val.to_string());
                    }
                }
            }
        }
    }

    // 继承应用显存/内存/量化预算设置
    if !cfg.vram_budget.trim().is_empty() && cfg.vram_budget != "auto" {
        args.push("--vram-budget".into());
        args.push(cfg.vram_budget.clone());
    }
    if !cfg.ram_budget.trim().is_empty() && cfg.ram_budget != "auto" {
        args.push("--ram-budget".into());
        args.push(cfg.ram_budget.clone());
    }
    if cfg.quant_profile == "w4a8" {
        args.push("--quant".into());
        args.push("dit=w4a8".into());
    } else if cfg.quant_profile == "nvfp4" {
        args.push("--quant".into());
        args.push("dit=nvfp4".into());
    }
    if let Some(pk) = cfg.plato_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--plato-key".into());
        args.push(pk.to_string());
    }

    args.push("-o".into());
    args.push(out_path.to_string_lossy().to_string());
    args
}

/// 直连 `tela.exe render` 执行单次推理（自动释放常驻 serve 显存、绑定 JobObject、支持实时阶段进度与取消）
#[allow(clippy::too_many_arguments)]
pub async fn run_tela_cli_render(
    app: Option<&AppHandle>,
    paths: &AppPaths,
    supervisor: &TelaSupervisor,
    controller: Option<&RenderController>,
    cfg: &AppConfig,
    body: &Value,
    out_path: &Path,
    is_image_output: bool,
    job_id: &str,
    project_id: &str,
    shot_id: &str,
    shot_title: &str,
) -> AppResult<f64> {
    let tela_bin = paths.effective_tela_bin(cfg);
    if !tela_bin.exists() {
        return Err(AppError::msg(format!("引擎程序缺失: {}", tela_bin.display())));
    }

    // 先释放常驻 tela serve 占用的显存，防止双进程争抢显存
    let _ = supervisor.free_vram().await;

    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let mut temp_files: Vec<PathBuf> = Vec::new();
    let prompt_file = if let Some(prompt) = body.get("prompt").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let p = paths.cache_dir.join(format!("cli_prompt_{uid}.txt"));
        tokio::fs::write(&p, prompt.as_bytes()).await?;
        temp_files.push(p.clone());
        Some(p)
    } else {
        None
    };
    let prompt_neg_file = if let Some(neg) = body.get("prompt_neg").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        let p = paths.cache_dir.join(format!("cli_prompt_neg_{uid}.txt"));
        tokio::fs::write(&p, neg.as_bytes()).await?;
        temp_files.push(p.clone());
        Some(p)
    } else {
        None
    };

    // 兜底保护：非独立超分任务若遗漏 model 字段，自动补齐本地已安装主模型，避免 tela render 误读不存在的 default.txt
    let mut effective_body = body.clone();
    let has_model = effective_body
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let is_standalone_upscaler = effective_body
        .get("upscaler")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("none") && !s.eq_ignore_ascii_case("off"))
        .unwrap_or(false)
        || effective_body
            .get("options")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter().filter_map(|x| x.as_str()).any(|s| {
                    let low = s.to_ascii_lowercase();
                    low.starts_with("upscaler=") && low != "upscaler=none" && low != "upscaler=off"
                })
            })
            .unwrap_or(false)
            && !has_model;
    if !has_model && !is_standalone_upscaler {
        let inv = scan_model_inventory(paths, cfg);
        if let Some(fallback_ckpt) = pick_best_image_model(&inv, is_image_output) {
            if let Some(obj) = effective_body.as_object_mut() {
                obj.insert("model".into(), json!(fallback_ckpt));
            }
        }
    }

    let args = build_cli_render_args(
        &effective_body,
        cfg,
        out_path,
        is_image_output,
        prompt_file.as_deref(),
        prompt_neg_file.as_deref(),
    );

    let emit_progress = |progress: u32, label: &str, elapsed_s: f64| {
        if let Some(handle) = app {
            let _ = handle.emit(
                "tela://job-progress",
                JobProgressEvent {
                    job_id: job_id.to_string(),
                    project_id: project_id.to_string(),
                    shot_id: shot_id.to_string(),
                    shot_title: shot_title.to_string(),
                    status: "in_progress".to_string(),
                    progress,
                    phase_label: label.to_string(),
                    elapsed_s,
                    preview_url: None,
                    preview_seq: 0,
                    error: None,
                },
            );
        }
    };

    let started = Instant::now();
    emit_progress(5, "准备编码参考素材与提示词...", 0.0);

    let mut cmd = Command::new(&tela_bin);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in paths.build_tela_env(cfg, None) {
        cmd.env(k, v);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::msg(format!("启动直连推理进程失败: {e}")))?;

    let job_obj = WinJobObject::new();
    if let (Some(jo), Some(pid)) = (&job_obj, child.id()) {
        jo.assign_pid(pid);
    }

    let total_steps = body.get("steps").and_then(|v| v.as_u64()).unwrap_or(14).max(1) as f64;
    let err_lines = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));

    let stderr_task = child.stderr.take().map(|stderr| {
        let err_buf = err_lines.clone();
        let app_clone = app.cloned();
        let job_id_s = job_id.to_string();
        let project_id_s = project_id.to_string();
        let shot_id_s = shot_id.to_string();
        let shot_title_s = shot_title.to_string();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            let mut cur_progress: u32 = 5;
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim().to_string();
                if trimmed.is_empty() {
                    continue;
                }
                {
                    let mut buf = err_buf.lock().await;
                    if buf.len() >= 64 {
                        buf.remove(0);
                    }
                    buf.push(trimmed.clone());
                }
                let (next_p, label): (Option<u32>, Option<String>) = if trimmed.contains("text_encoder") {
                    (Some(10), Some("正在编码提示词与参考素材...".into()))
                } else if trimmed.contains("codecs released") || trimmed.contains("dit_load") {
                    (Some(24), Some("正在加载视频生成权重...".into()))
                } else if trimmed.contains("dit_stream") {
                    (Some(32), Some("视频与原生音频生成中...".into()))
                } else if let Some(rest) = trimmed.strip_prefix("spectral step=") {
                    let step_num = rest
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(1.0);
                    let pct = (34.0 + (step_num / total_steps).clamp(0.0, 1.0) * 50.0) as u32;
                    (Some(pct), Some(format!("视频与原生音频生成中 ({pct}%)")))
                } else if trimmed.contains("decode video_vae") || trimmed.contains("video_vae loaded") {
                    (Some(88), Some("正在解码并封装成片...".into()))
                } else if trimmed.starts_with("render ") || trimmed.starts_with("clip ") {
                    (Some(96), Some("正在收尾写入成片...".into()))
                } else {
                    (None, None)
                };

                if let (Some(p), Some(lbl)) = (next_p, label) {
                    if p > cur_progress {
                        cur_progress = p;
                    }
                    if let Some(handle) = &app_clone {
                        let _ = handle.emit(
                            "tela://job-progress",
                            JobProgressEvent {
                                job_id: job_id_s.clone(),
                                project_id: project_id_s.clone(),
                                shot_id: shot_id_s.clone(),
                                shot_title: shot_title_s.clone(),
                                status: "in_progress".to_string(),
                                progress: cur_progress,
                                phase_label: lbl,
                                elapsed_s: started.elapsed().as_secs_f64(),
                                preview_url: None,
                                preview_seq: 0,
                                error: None,
                            },
                        );
                    }
                }
            }
        })
    });

    let stdout_task = child.stdout.take().map(|stdout| {
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(_)) = reader.next_line().await {}
        })
    });

    let status = loop {
        if let Some(ctrl) = controller {
            if ctrl.is_cancelled() {
                let _ = child.kill().await;
                let _ = child.wait().await;
                for tmp in temp_files {
                    let _ = tokio::fs::remove_file(tmp).await;
                }
                return Err(AppError::msg("已取消当前生成任务"));
            }
        }
        if let Some(st) = child.try_wait()? {
            break st;
        }
        tokio::time::sleep(Duration::from_millis(180)).await;
    };

    if let Some(t) = stderr_task {
        let _ = t.await;
    }
    if let Some(t) = stdout_task {
        let _ = t.await;
    }
    drop(job_obj);
    for tmp in temp_files {
        let _ = tokio::fs::remove_file(tmp).await;
    }

    if !status.success() || !out_path.is_file() {
        let lines = err_lines.lock().await;
        let last_err = lines
            .iter()
            .rev()
            .find(|l| {
                let low = l.to_ascii_lowercase();
                low.contains("error") || low.contains("failed") || low.contains("cannot") || low.contains("missing")
            })
            .or_else(|| lines.last())
            .cloned()
            .unwrap_or_else(|| format!("渲染进程异常退出 ({})", status.code().unwrap_or(-1)));
        return Err(AppError::msg(translate_common_error(&last_err)));
    }

    Ok(started.elapsed().as_secs_f64() * 1000.0)
}

pub fn extract_tela_error(raw: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        if let Some(m) = v.pointer("/error/message").and_then(|x| x.as_str()) {
            return translate_common_error(m);
        }
        if let Some(m) = v.get("error").and_then(|x| x.as_str()) {
            return translate_common_error(m);
        }
    }
    translate_common_error(raw.trim())
}

pub fn translate_common_error(msg: &str) -> String {
    let low = msg.to_ascii_lowercase();
    if low.contains("out of memory") || low.contains("oom") {
        return "显存不足：请在「系统设置」中调低显存预算档位，或点击顶部「释放显存」后重试。".to_string();
    }
    if low.contains("missing required") && low.contains("prompt") {
        return "请求缺少画面描述，或所选超分模型尚未安装导致引擎回退到普通生成模式，请检查模型中心安装状态后重试。".to_string();
    }
    if low.contains("flash vae not found") || low.contains("ema vae not found") {
        return format!("缺少配套超分 VAE 解码器，请前往「模型中心」补齐对应超分包：{msg}");
    }
    if low.contains("prompt-neg") || low.contains("negative prompt") {
        return "CFG > 1.0 需要提供非空负向提示词，请在「高级参数」中检查负向提示词或切换为极速样片模式。".to_string();
    }
    if low.contains("spectral: cannot be combined") {
        return format!("当前镜头选项与光谱加速冲突，请关闭光谱加速后重试：{msg}");
    }
    if low.contains("not found") && low.contains("vae") {
        return format!("缺少配套解码器权重，请前往「模型中心」补齐：{msg}");
    }
    if low.contains("model_not_found") || low.contains("model not found") {
        return format!("未找到指定模型，请检查模型中心安装状态：{msg}");
    }
    if msg.is_empty() {
        "引擎处理异常，请查看诊断日志或重启引擎后重试".to_string()
    } else {
        msg.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_ledger_gate_bug_detection() {
        assert!(is_ledger_gate_bug("cannot upgrade shared ledger gate"));
        assert!(is_ledger_gate_bug("{\"error\":{\"message\":\"cannot upgrade shared ledger gate\"}}"));
        assert!(!is_ledger_gate_bug("out of memory"));
    }

    #[test]
    fn test_build_cli_render_args_for_r2v_with_refs_and_options() {
        let body = json!({
            "model": "minimax_h3_ref2va_pruned_int8_convrot.safetensors",
            "prompt": "<Picture 1> girl smiling",
            "prompt_neg": "blurry",
            "width": 512,
            "height": 896,
            "frames": 124,
            "seed": 42,
            "steps": 14,
            "cfg": 1.0,
            "sampler": "euler",
            "pix_fmt": "yuv420p",
            "audio": "generate",
            "images": ["L:/a.webp", "L:/b.png"],
            "options": [
                "lora=pika_h3_flex_ref2va_v1_bf16.safetensors:0.90:fold",
                "spectral=on",
                "step-cache=liteca",
                "facefix=on"
            ]
        });
        let mut cfg = AppConfig::default();
        cfg.vram_budget = "12gb".into();
        let args = build_cli_render_args(
            &body,
            &cfg,
            Path::new("L:/out.mp4"),
            false,
            Some(Path::new("L:/prompt.txt")),
            Some(Path::new("L:/neg.txt")),
        );
        assert!(args.windows(2).any(|w| w == ["--checkpoint", "minimax_h3_ref2va_pruned_int8_convrot.safetensors"]));
        assert!(args.windows(2).any(|w| w == ["--prompt", "@L:/prompt.txt"]));
        assert!(args.windows(2).any(|w| w == ["--prompt-neg", "@L:/neg.txt"]));
        assert!(args.windows(2).any(|w| w == ["--ref", "L:/a.webp"]));
        assert!(args.windows(2).any(|w| w == ["--ref", "L:/b.png"]));
        assert!(args.windows(2).any(|w| w == ["--spectral", "on"]));
        assert!(args.windows(2).any(|w| w == ["--step-cache", "liteca"]));
        assert!(args.windows(2).any(|w| w == ["--vram-budget", "12gb"]));
        assert!(args.iter().any(|a| a == "--facefix"));
        assert!(args.windows(2).any(|w| w == ["-o", "L:/out.mp4"]));
    }
}
