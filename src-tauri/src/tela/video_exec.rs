//! 统一视频任务执行引擎（导演台分镜渲染 / 分镜超清 / 快捷视频创作 / 快捷视频超清共用）
//!
//! 封装完整的 HTTP `/v1/videos` 提交 → 650ms 轮询 + 实时 TAE 预览 → 取消清理 →
//! ledger-gate / OOM / HTTP-disallowed 自动 CLI 回退 → 流式下载 MP4 的状态机，
//! 彻底消除 `tela::client` 与 `quick_lab` 之间 350+ 行的重复轮询与回退逻辑。

use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::events::AppEventSink;
use crate::media::server::LocalMediaServer;
use crate::paths::{AppConfig, AppPaths};
use crate::tela::cli::{
    extract_tela_error, is_http_option_disallowed, is_ledger_gate_bug, is_vram_oom_error,
    requires_cli_render, run_tela_cli_render, translate_common_error,
};
use crate::tela::controller::{ProgressReporter, RenderController};
use crate::tela::supervisor::TelaSupervisor;

pub struct VideoExecOutcome {
    pub job_id: String,
    pub wall_ms: Option<f64>,
    pub execution_path: &'static str,
    pub last_preview_seq: u64,
}

pub struct VideoExecFailure {
    pub error: AppError,
    pub cancelled: bool,
    pub execution_path: &'static str,
}

/// 提交并执行单个视频推理/超清作业，将成品 MP4 写入 `out_mp4`。
///
/// 失败或取消时会自动推送终止态进度事件并清理临时预览帧与残留输出文件，
/// 调用方只需在 `Err(f)` 中补写自身上下文对应的历史账本记录。
#[allow(clippy::too_many_arguments)]
pub async fn execute_video_job(
    app: &AppEventSink,
    paths: &AppPaths,
    media_server: &LocalMediaServer,
    supervisor: &TelaSupervisor,
    controller: &RenderController,
    cfg: &AppConfig,
    project_id: &str,
    shot_id: &str,
    shot_title: &str,
    body: &Value,
    out_mp4: &Path,
) -> Result<VideoExecOutcome, VideoExecFailure> {
    let http = supervisor.http();
    let mut use_cli_fallback = requires_cli_render(body);
    let mut job_id = format!("cli_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let mut final_wall_ms: Option<f64> = None;
    let mut port: u16 = 0;
    let mut api_key = String::new();
    let mut reporter = ProgressReporter::new(Some(app), &job_id, project_id, shot_id, shot_title);

    if !use_cli_fallback {
        let (p, k) = supervisor
            .ensure_started(cfg)
            .await
            .map_err(|error| VideoExecFailure {
                error,
                cancelled: false,
                execution_path: "serve",
            })?;
        port = p;
        api_key = k;

        let payload_bytes = serde_json::to_vec(body).map_err(|e| VideoExecFailure {
            error: AppError::from(e),
            cancelled: false,
            execution_path: "serve",
        })?;
        let submit_url = format!("http://127.0.0.1:{port}/v1/videos");

        let resp = http
            .post(&submit_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("Content-Type", "application/json")
            .header("Content-Length", payload_bytes.len().to_string())
            .body(payload_bytes)
            .send()
            .await
            .map_err(|e| VideoExecFailure {
                error: AppError::from(e),
                cancelled: false,
                execution_path: "serve",
            })?;

        let status = resp.status();
        let resp_text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            if is_http_option_disallowed(&resp_text) {
                use_cli_fallback = true;
            } else {
                let friendly = extract_tela_error(&resp_text);
                reporter.with_job_id("");
                reporter.failed("提交失败", 0, 0.0, 0, friendly.clone());
                return Err(VideoExecFailure {
                    error: AppError::msg(friendly),
                    cancelled: false,
                    execution_path: "serve",
                });
            }
        } else {
            let created: Value = serde_json::from_str(&resp_text).map_err(|e| VideoExecFailure {
                error: AppError::from(e),
                cancelled: false,
                execution_path: "serve",
            })?;
            job_id = created
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| VideoExecFailure {
                    error: AppError::msg("引擎未返回有效任务 ID"),
                    cancelled: false,
                    execution_path: "serve",
                })?
                .to_string();
            reporter.with_job_id(&job_id);
            controller.set_active_job(Some(job_id.clone())).await;
            reporter.emit("queued", 1, "已进入队列，正在准备权重...", 0.0);
        }
    }

    let preview_file = paths.live_preview_dir.join(format!("{job_id}.png"));
    let mut last_preview_seq: u64 = 0;

    if !use_cli_fallback {
        let status_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
        let preview_endpoint = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/preview");
        let preview_rel = format!("data/live_preview/{job_id}.png");

        loop {
            tokio::time::sleep(Duration::from_millis(650)).await;
            if controller.is_cancelled() {
                let _ = http
                    .delete(&status_url)
                    .header("Authorization", format!("Bearer {api_key}"))
                    .send()
                    .await;
                let _ = tokio::fs::remove_file(&preview_file).await;
                controller.set_active_job(None).await;
                reporter.cancelled(0.0, last_preview_seq);
                return Err(VideoExecFailure {
                    error: AppError::msg("已取消当前生成任务"),
                    cancelled: true,
                    execution_path: "serve",
                });
            }

            let poll = http
                .get(&status_url)
                .header("Authorization", format!("Bearer {api_key}"))
                .send()
                .await
                .map_err(|e| VideoExecFailure {
                    error: AppError::from(e),
                    cancelled: false,
                    execution_path: "serve",
                })?;

            if !poll.status().is_success() {
                let _ = tokio::fs::remove_file(&preview_file).await;
                controller.set_active_job(None).await;
                return Err(VideoExecFailure {
                    error: AppError::msg("查询生成进度失败，请检查引擎状态"),
                    cancelled: false,
                    execution_path: "serve",
                });
            }

            let info: Value = poll.json().await.map_err(|e| VideoExecFailure {
                error: AppError::from(e),
                cancelled: false,
                execution_path: "serve",
            })?;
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
                    .unwrap_or("生成失败")
                    .to_string();
                let _ = tokio::fs::remove_file(&preview_file).await;
                let _ = http
                    .delete(&status_url)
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
                reporter.failed("生成失败", progress, elapsed_s, last_preview_seq, friendly.clone());
                return Err(VideoExecFailure {
                    error: AppError::msg(friendly),
                    cancelled: false,
                    execution_path: "serve",
                });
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

            reporter.emit_full(
                st,
                progress,
                phase_label,
                elapsed_s,
                preview_url,
                last_preview_seq,
                None,
            );
        }
    }

    let _ = tokio::fs::remove_file(&preview_file).await;

    let resolved_wall_ms = if use_cli_fallback {
        match run_tela_cli_render(
            Some(app),
            paths,
            supervisor,
            Some(controller),
            cfg,
            body,
            out_mp4,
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
                let _ = tokio::fs::remove_file(out_mp4).await;
                controller.set_active_job(None).await;
                let msg = err.to_string();
                let cancelled = msg.contains("已取消");
                reporter.terminal_err(&msg, "生成失败", 0.0, 0);
                return Err(VideoExecFailure {
                    error: err,
                    cancelled,
                    execution_path: "cli_fallback",
                });
            }
        }
    } else {
        reporter.emit_full(
            "saving",
            98,
            "保存成片并生成缩略图...",
            final_wall_ms.unwrap_or(0.0) / 1000.0,
            None,
            last_preview_seq,
            None,
        );

        let content_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}/content");
        let dl = http
            .get(&content_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await
            .map_err(|e| VideoExecFailure {
                error: AppError::from(e),
                cancelled: false,
                execution_path: "serve",
            })?;
        if !dl.status().is_success() {
            controller.set_active_job(None).await;
            return Err(VideoExecFailure {
                error: AppError::msg("下载生成视频失败"),
                cancelled: false,
                execution_path: "serve",
            });
        }

        let write_res: AppResult<()> = async {
            let mut file = tokio::fs::File::create(out_mp4).await?;
            let mut stream = dl.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let data = chunk?;
                file.write_all(&data).await?;
            }
            file.flush().await?;
            Ok(())
        }
        .await;
        if let Err(err) = write_res {
            let _ = tokio::fs::remove_file(out_mp4).await;
            controller.set_active_job(None).await;
            return Err(VideoExecFailure {
                error: err,
                cancelled: false,
                execution_path: "serve",
            });
        }

        let del_url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
        let _ = http
            .delete(&del_url)
            .header("Authorization", format!("Bearer {api_key}"))
            .send()
            .await;
        controller.set_active_job(None).await;
        final_wall_ms
    };

    Ok(VideoExecOutcome {
        job_id,
        wall_ms: resolved_wall_ms,
        execution_path: if use_cli_fallback {
            "cli_fallback"
        } else {
            "serve"
        },
        last_preview_seq,
    })
}
