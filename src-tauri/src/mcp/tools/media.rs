//! MCP 视觉审片（抽帧/网格预览）、全局资产检索、截帧、音频提取与场景切镜工具

use std::path::Path;

use base64::Engine as _;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::mcp::tools::helpers::{opt_str, req_str};
use crate::mcp::tools::{McpContext, McpToolOutput};
use crate::media::ffmpeg;
use crate::process::silent_tokio_cmd;
use crate::project::store;
use crate::quick_lab;

pub(super) async fn tool_inspect_media(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let rel = req_str(args, "relPath")?;
    let abs = ctx.paths.resolve_safe_rel_path(&rel)?;
    if !abs.is_file() {
        return Err(AppError::msg(format!("媒体文件不存在: {rel}")));
    }

    let max_side = args
        .get("maxSide")
        .and_then(|v| v.as_u64())
        .unwrap_or(960)
        .clamp(256, 1280) as u32;
    let ext = abs
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_video = matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv" | "avi");
    let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp");
    if !is_video && !is_image {
        return Err(AppError::msg(format!("暂不支持视觉查看该文件类型: .{ext}")));
    }

    let probed = ffmpeg::probe_video(&ctx.paths, &abs).await.ok();
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let tmp_jpg = ctx.paths.cache_dir.join(format!("mcp_inspect_{uid}.jpg"));

    let mut sampled_timestamps: Vec<f64> = Vec::new();
    let ok_render = if is_image {
        let vf = format!(
            "scale='min({max_side},iw)':'min({max_side},ih)':force_original_aspect_ratio=decrease"
        );
        run_ffmpeg_quick(
            &ctx.paths.ffmpeg_bin,
            &["-y", "-v", "error", "-i"],
            &abs,
            &["-frames:v", "1", "-vf", &vf, "-q:v", "4"],
            &tmp_jpg,
        )
        .await
    } else if let Some(t) = args.get("timeSec").and_then(|v| v.as_f64()) {
        let dur = probed.as_ref().map(|p| p.duration_sec).unwrap_or(5.0).max(0.1);
        let ts = t.clamp(0.0, (dur - 0.05).max(0.0));
        sampled_timestamps.push((ts * 100.0).round() / 100.0);
        let vf = format!(
            "scale='min({max_side},iw)':'min({max_side},ih)':force_original_aspect_ratio=decrease"
        );
        run_ffmpeg_quick(
            &ctx.paths.ffmpeg_bin,
            &["-y", "-v", "error", "-ss", &format!("{ts:.3}"), "-i"],
            &abs,
            &["-frames:v", "1", "-vf", &vf, "-q:v", "4"],
            &tmp_jpg,
        )
        .await
    } else {
        let n = args
            .get("gridFrames")
            .and_then(|v| v.as_u64())
            .unwrap_or(4)
            .clamp(1, 4) as usize;
        let dur = probed.as_ref().map(|p| p.duration_sec).unwrap_or(5.0).max(0.2);
        let tile = match n {
            1 => "1x1",
            2 => "2x1",
            _ => "2x2",
        };
        let cell_w = if n == 1 { max_side } else { (max_side / 2).max(240) };
        let fps_rate = (n as f64 / dur).max(0.05);
        for i in 0..n {
            let ts = dur * (i as f64 + 0.5) / n as f64;
            sampled_timestamps.push((ts * 100.0).round() / 100.0);
        }
        let vf = format!(
            "fps={fps_rate:.4},scale={cell_w}:-2:force_original_aspect_ratio=decrease,tile={tile}:padding=6:margin=6:color=0x181a20"
        );
        let rendered = run_ffmpeg_quick(
            &ctx.paths.ffmpeg_bin,
            &["-y", "-v", "error", "-i"],
            &abs,
            &["-frames:v", "1", "-vf", &vf, "-q:v", "4"],
            &tmp_jpg,
        )
        .await;
        if rendered {
            true
        } else {
            // 极短视频兜底取首帧
            run_ffmpeg_quick(
                &ctx.paths.ffmpeg_bin,
                &["-y", "-v", "error", "-i"],
                &abs,
                &["-frames:v", "1", "-vf", &format!("scale='min({max_side},iw)':-2"), "-q:v", "4"],
                &tmp_jpg,
            )
            .await
        }
    };

    let mut images = Vec::new();
    let mut preview_bytes = 0usize;
    if ok_render && tmp_jpg.is_file() {
        if let Ok(bytes) = tokio::fs::read(&tmp_jpg).await {
            preview_bytes = bytes.len();
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            images.push(("image/jpeg".to_string(), b64));
        }
        let _ = tokio::fs::remove_file(&tmp_jpg).await;
    }

    Ok(McpToolOutput {
        data: json!({
            "relPath": rel,
            "kind": if is_video { "video" } else { "image" },
            "probed": probed,
            "sampledTimestampsSec": sampled_timestamps,
            "previewBytes": preview_bytes,
            "hasPreviewImage": !images.is_empty(),
        }),
        images,
    })
}

async fn run_ffmpeg_quick(
    ffmpeg_bin: &Path,
    pre_args: &[&str],
    input: &Path,
    post_args: &[&str],
    output: &Path,
) -> bool {
    if !ffmpeg_bin.exists() {
        return false;
    }
    let mut cmd = silent_tokio_cmd(ffmpeg_bin);
    cmd.args(pre_args).arg(input).args(post_args).arg(output);
    matches!(cmd.output().await, Ok(o) if o.status.success() && output.is_file())
}

pub(super) async fn tool_capture_video_frame(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let video_rel = req_str(args, "videoRelPath")?;
    let vid_abs = ctx.paths.resolve_safe_rel_path(&video_rel)?;
    let position = opt_str(args, "position").unwrap_or_else(|| "time".to_string());
    let time_sec = match position.as_str() {
        "first" => 0.05,
        "last" => {
            let info = ffmpeg::probe_video(&ctx.paths, &vid_abs).await.ok();
            info.map(|i| (i.duration_sec - 0.08).max(0.0)).unwrap_or(0.0)
        }
        _ => args.get("timeSec").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0),
    };

    let proj_dir = store::project_dir(&ctx.paths, &project_id)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let out_png = proj_dir.join("assets").join(format!("frame_{uid}.png"));
    ffmpeg::capture_frame(&ctx.paths, &vid_abs, time_sec, &out_png).await?;
    let rel_path = ctx
        .paths
        .to_rel_path(&out_png)
        .ok_or_else(|| AppError::msg("无法计算截帧相对路径"))?;

    Ok(McpToolOutput::json(json!({
        "relPath": rel_path,
        "timeSec": time_sec,
    })))
}

pub(super) async fn tool_extract_audio(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let video_rel = req_str(args, "videoRelPath")?;
    let vid_abs = ctx.paths.resolve_safe_rel_path(&video_rel)?;
    let proj_dir = store::project_dir(&ctx.paths, &project_id)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let out_wav = proj_dir.join("assets").join(format!("audio_{uid}.wav"));
    ffmpeg::extract_audio(&ctx.paths, &vid_abs, &out_wav).await?;
    let probed = ffmpeg::probe_video(&ctx.paths, &out_wav).await.ok();
    let rel_path = ctx
        .paths
        .to_rel_path(&out_wav)
        .ok_or_else(|| AppError::msg("无法计算音轨相对路径"))?;

    Ok(McpToolOutput::json(json!({
        "relPath": rel_path,
        "durationSec": probed.as_ref().map(|p| p.duration_sec),
    })))
}


pub(super) async fn tool_list_assets(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    use std::collections::HashSet;

    let media_filter = opt_str(args, "mediaType").unwrap_or_else(|| "all".to_string());
    let search_low = opt_str(args, "search").map(|s| s.to_ascii_lowercase());
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(40)
        .clamp(1, 200) as usize;

    let mut items: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_asset = |rel: String,
                          thumb: Option<String>,
                          mtype: &str,
                          name: String,
                          source_label: &str,
                          subtitle: Option<String>,
                          created_at: i64| {
        if media_filter != "all" && media_filter != mtype {
            return;
        }
        let norm = rel.trim().replace('\\', "/");
        if norm.is_empty() || !seen.insert(norm.clone()) {
            return;
        }
        let Ok(abs) = ctx.paths.resolve_safe_rel_path(&norm) else {
            return;
        };
        if !abs.is_file() {
            return;
        }
        if let Some(kw) = &search_low {
            let hay = format!(
                "{} {} {} {}",
                name,
                source_label,
                subtitle.as_deref().unwrap_or(""),
                norm
            )
            .to_ascii_lowercase();
            if !hay.contains(kw) {
                return;
            }
        }
        items.push(json!({
            "mediaType": mtype,
            "relPath": norm,
            "thumbRelPath": thumb,
            "filename": name,
            "sourceLabel": source_label,
            "subtitle": subtitle,
            "createdAt": created_at,
        }));
    };

    if let Ok(qlist) = quick_lab::list_history(&ctx.paths) {
        for q in qlist {
            let is_img = q.kind == "image"
                || matches!(
                    Path::new(&q.rel_path)
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref(),
                    Some("png" | "jpg" | "jpeg" | "webp" | "bmp")
                );
            let mtype = if is_img { "image" } else { "video" };
            let label = match q.kind.as_str() {
                "image" => "快速静帧",
                "upscale" => "超清放大",
                _ => "快速视频",
            };
            push_asset(
                q.rel_path,
                q.thumb_rel_path,
                mtype,
                q.prompt.chars().take(36).collect(),
                label,
                q.model,
                q.created_at,
            );
        }
    }

    if let Ok(projects) = store::list_projects(&ctx.paths) {
        for sum in projects {
            let Ok(proj) = store::get_project(&ctx.paths, &sum.id) else {
                continue;
            };
            for shot in &proj.shots {
                for take in &shot.takes {
                    push_asset(
                        take.rel_path.clone(),
                        take.thumb_rel_path.clone(),
                        "video",
                        format!("{} · {}", proj.title, shot.title),
                        "分镜成片",
                        take.preset.clone(),
                        take.created_at,
                    );
                }
            }
            for img in &proj.shared.images {
                push_asset(
                    img.rel_path.clone(),
                    None,
                    "image",
                    if img.alias.is_empty() {
                        img.original_name.clone().unwrap_or_else(|| "剧组图片".into())
                    } else {
                        img.alias.clone()
                    },
                    "剧组图片",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
            for vid in &proj.shared.videos {
                push_asset(
                    vid.rel_path.clone(),
                    vid.thumb_rel_path.clone(),
                    "video",
                    if vid.alias.is_empty() {
                        vid.original_name.clone().unwrap_or_else(|| "剧组视频".into())
                    } else {
                        vid.alias.clone()
                    },
                    "剧组视频",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
            for aud in &proj.shared.audios {
                push_asset(
                    aud.rel_path.clone(),
                    None,
                    "audio",
                    if aud.alias.is_empty() {
                        aud.original_name.clone().unwrap_or_else(|| "剧组音频".into())
                    } else {
                        aud.alias.clone()
                    },
                    "剧组音频",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
        }
    }

    if let Ok(entries) = std::fs::read_dir(&ctx.paths.outputs_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(ext) = p.extension().and_then(|s| s.to_str()) else {
                continue;
            };
            if !ext.eq_ignore_ascii_case("mp4") && !ext.eq_ignore_ascii_case("mov") {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("export.mp4")
                .to_string();
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            if let Some(rel) = ctx.paths.to_rel_path(&p) {
                push_asset(rel, None, "video", name, "导出成片", None, mtime);
            }
        }
    }

    items.sort_by(|a, b| {
        let ta = a.get("createdAt").and_then(|v| v.as_i64()).unwrap_or(0);
        let tb = b.get("createdAt").and_then(|v| v.as_i64()).unwrap_or(0);
        tb.cmp(&ta)
    });
    let total = items.len();
    items.truncate(limit);
    Ok(McpToolOutput::json(json!({
        "total": total,
        "count": items.len(),
        "items": items,
    })))
}

pub(super) async fn tool_detect_video_scenes(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let rel = req_str(args, "videoRelPath")?;
    let threshold = args
        .get("threshold")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.32)
        .clamp(0.05, 0.9);
    let min_scene_sec = args
        .get("minSceneSec")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.5)
        .clamp(0.3, 30.0);
    let abs = ctx.paths.resolve_safe_rel_path(&rel)?;
    if !abs.is_file() {
        return Err(AppError::msg("目标视频文件不存在"));
    }
    let res = ffmpeg::detect_scenes(&ctx.paths, &abs, threshold, min_scene_sec).await?;
    Ok(McpToolOutput::json(serde_json::to_value(res)?))
}

