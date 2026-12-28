//! 导演项目整片混音导出服务（桌面端/WebUI 命令与 MCP 共用单一实现）

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;

use crate::error::{AppError, AppResult};
use crate::events::AppEventSink;
use crate::history::{self, GenerationRecord};
use crate::media::ffmpeg::{self, AudioMixClip};
use crate::paths::AppPaths;
use crate::project::store;
use crate::tela::compiler::compute_canvas_dimensions;

pub struct ExportMovieResult {
    pub output_path: String,
    pub rel_path: Option<String>,
    pub width: u32,
    pub height: u32,
    pub clip_count: usize,
    pub mixed_audio_clip_count: usize,
}

/// 将导演项目所有已渲染分镜的当前激活 Take 与多轨音频合成为最终 MP4，并自动写入生成历史账本。
pub async fn export_project_movie(
    app: Option<&AppEventSink>,
    paths: &AppPaths,
    project_id: &str,
    out_path: Option<String>,
    scale_mode: Option<String>,
    mute_audio: bool,
    history_source: &str,
) -> AppResult<ExportMovieResult> {
    let submitted_at = store::now_ms();
    let started = Instant::now();
    let project = store::get_project(paths, project_id)?;

    let mut clip_paths: Vec<PathBuf> = Vec::new();
    let mut max_native_w: u32 = 0;
    let mut max_native_h: u32 = 0;

    for s in &project.shots {
        let active = s
            .active_take_id
            .as_deref()
            .and_then(|aid| s.takes.iter().find(|t| t.id == aid))
            .or_else(|| s.takes.first());
        if let Some(take) = active {
            if let Ok(abs) = paths.resolve_safe_rel_path(&take.rel_path) {
                if abs.is_file() {
                    if let (Some(tw), Some(th)) = (take.width, take.height) {
                        if tw * th > max_native_w * max_native_h {
                            max_native_w = tw;
                            max_native_h = th;
                        }
                    }
                    clip_paths.push(abs);
                }
            }
        }
    }
    if clip_paths.is_empty() {
        return Err(AppError::msg("当前项目还没有已渲染的分镜成片"));
    }

    let (base_w, base_h) = compute_canvas_dimensions(
        &project.canvas.aspect_ratio,
        project.canvas.megapixels,
        project.canvas.custom_width,
        project.canvas.custom_height,
    );

    let effective_scale_mode = scale_mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("native")
        .to_string();

    let (w, h) = match effective_scale_mode.as_str() {
        "canvas" => (base_w, base_h),
        "2x" => ((base_w * 2).min(3840), (base_h * 2).min(2160)),
        "1080p" => {
            let ratio = base_w as f64 / base_h.max(1) as f64;
            if ratio >= 1.0 {
                (((1080.0 * ratio).round() as u32 / 2) * 2, 1080)
            } else {
                (1080, ((1080.0 / ratio).round() as u32 / 2) * 2)
            }
        }
        _ => {
            if max_native_w >= 256 && max_native_h >= 256 {
                (max_native_w, max_native_h)
            } else {
                (base_w, base_h)
            }
        }
    };

    let target = match out_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.starts_with("__web_auto__"))
    {
        Some(p) => PathBuf::from(p),
        None => {
            let safe_title: String = project
                .title
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '_' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(30)
                .collect();
            let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
            paths.outputs_dir.join(format!(
                "{}_{}.mp4",
                if safe_title.is_empty() {
                    "movie"
                } else {
                    &safe_title
                },
                ts
            ))
        }
    };

    let any_solo = project.audio_tracks.iter().any(|t| t.solo);
    let mut extra_audio_clips: Vec<AudioMixClip> = Vec::new();
    if !mute_audio {
        for track in &project.audio_tracks {
            if track.muted || (any_solo && !track.solo) {
                continue;
            }
            let t_vol = track.volume.clamp(0.0, 2.0);
            if t_vol <= 0.001 {
                continue;
            }
            for clip in &track.clips {
                if clip.muted || clip.duration_sec <= 0.05 {
                    continue;
                }
                let eff_vol = (clip.volume * t_vol).clamp(0.0, 2.0);
                if eff_vol <= 0.001 {
                    continue;
                }
                if let Ok(abs) = paths.resolve_safe_rel_path(&clip.rel_path) {
                    if abs.is_file() {
                        extra_audio_clips.push(AudioMixClip {
                            path: abs,
                            start_sec: clip.start_sec.max(0.0),
                            trim_start_sec: clip.trim_start_sec.max(0.0),
                            duration_sec: clip.duration_sec.max(0.05),
                            volume: eff_vol,
                            fade_in_sec: clip.fade_in_sec.max(0.0),
                            fade_out_sec: clip.fade_out_sec.max(0.0),
                        });
                    }
                }
            }
        }
    }

    let refs: Vec<&Path> = clip_paths.iter().map(|p| p.as_path()).collect();
    ffmpeg::export_movie(
        paths,
        &refs,
        w,
        h,
        project.canvas.fps,
        mute_audio,
        project.video_track_muted,
        project.video_track_volume,
        &extra_audio_clips,
        &target,
    )
    .await?;

    let probed = ffmpeg::probe_video(paths, &target).await.ok();
    let out_rel = paths.to_rel_path(&target);
    let output_path = target.to_string_lossy().to_string();

    let mut rec = GenerationRecord::new(
        history_source,
        "video",
        "export",
        "succeeded",
        submitted_at,
        started.elapsed().as_millis() as i64,
        format!("{}（{} 个分镜合并成片）", project.title, clip_paths.len()),
    );
    rec.project_id = Some(project.id.clone());
    rec.project_title = Some(project.title.clone());
    rec.model = Some("FFmpeg 多轨混音封装".into());
    rec.preset = Some(effective_scale_mode.clone());
    rec.aspect_ratio = Some(project.canvas.aspect_ratio.clone());
    rec.width = probed.as_ref().map(|p| p.width).or(Some(w));
    rec.height = probed.as_ref().map(|p| p.height).or(Some(h));
    rec.media_duration_sec = probed.as_ref().map(|p| p.duration_sec);
    rec.fps = Some(project.canvas.fps);
    rec.audio_mode = Some(if mute_audio { "mute" } else { "mix" }.into());
    rec.output_rel_path = out_rel.clone();
    rec.output_abs_path = Some(output_path.clone());
    rec.file_size_bytes = history::file_size_of_path(&target);
    rec.execution_path = Some("ffmpeg".into());
    rec.extra_params = json!({
        "clipCount": clip_paths.len(),
        "mixedAudioClipCount": extra_audio_clips.len(),
        "scaleMode": effective_scale_mode,
        "muteAudio": mute_audio,
    });
    let _ = history::record_generation(app, paths, rec);

    Ok(ExportMovieResult {
        output_path,
        rel_path: out_rel,
        width: w,
        height: h,
        clip_count: clip_paths.len(),
        mixed_audio_clip_count: extra_audio_clips.len(),
    })
}
