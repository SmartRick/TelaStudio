use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::RwLock;

use crate::error::{AppError, AppResult};
use crate::events::AppEventSink;
use crate::history::{self, GenerationHistoryPage, GenerationHistoryQuery, GenerationRecord};
use crate::mcp::server::{McpService, McpStatus};
use crate::media::ffmpeg::{self, AudioMixClip, DetectShotsResponse, ProbedVideoInfo};
use crate::media::server::LocalMediaServer;
use crate::models::manager::{
    build_model_packs, compute_models_storage, delete_local_model_file, ModelDownloadManager,
    ModelPackInfo, ModelsStorageSummary,
};
use crate::paths::{AppConfig, AppPaths, AppPathsInfo};
use crate::project::store;
use crate::project::types::{
    DirectorMediaRef, DirectorProject, DirectorProjectSummary, DirectorSourceClip,
};
use crate::quick_lab::{self, QuickImageRequest, QuickOutputItem, QuickVideoRequest};
use crate::tela::client::{self, RenderController, WorkshopImageRequest, WorkshopImageResponse};
use crate::tela::doctor::{self, DoctorReport};
use crate::tela::supervisor::{EngineStatus, TelaSupervisor};

pub struct AppState {
    pub paths: AppPaths,
    pub config: Arc<RwLock<AppConfig>>,
    pub media_server: LocalMediaServer,
    pub supervisor: Arc<TelaSupervisor>,
    pub downloader: Arc<ModelDownloadManager>,
    pub render_ctrl: Arc<RenderController>,
    pub mcp_service: Arc<McpService>,
    pub events: AppEventSink,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapInfo {
    pub paths: AppPathsInfo,
    pub config: AppConfig,
    pub media_base_url: String,
    pub media_token: String,
    pub doctor: DoctorReport,
    pub engine: EngineStatus,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedMediaResponse {
    pub media: DirectorMediaRef,
    pub url: String,
    pub thumb_rel_path: Option<String>,
    pub thumb_url: Option<String>,
    pub probed: Option<ProbedVideoInfo>,
    pub audio_peaks: Option<Vec<f32>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbedAudioInfo {
    pub duration_sec: f64,
    pub peaks: Vec<f32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAssetItem {
    pub id: String,
    pub media_type: String, // "image" | "video" | "audio"
    pub rel_path: String,
    pub thumb_rel_path: Option<String>,
    pub filename: String,
    pub source_label: String,
    pub subtitle: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseBundle {
    pub tela_license: String,
    pub third_party_notices: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageDiagnostics {
    pub disk_total_bytes: Option<u64>,
    pub disk_avail_bytes: Option<u64>,
    pub models_bytes: u64,
    pub spill_bytes: u64,
    pub cache_bytes: u64,
    pub preview_bytes: u64,
    pub uploads_bytes: u64,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupCachesResult {
    pub freed_bytes: u64,
    pub stopped_engine: bool,
    pub skipped_active_spill: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDirEntry {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDirListing {
    pub current: String,
    pub parent: Option<String>,
    pub dirs: Vec<ServerDirEntry>,
    pub presets: Vec<ServerDirEntry>,
}

fn dir_size_bytes(dir: &std::path::Path, follow_symlinks: bool) -> u64 {
    fn walk(p: &std::path::Path, depth: usize, follow: bool, total: &mut u64) {
        if depth > 6 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(p) else {
            return;
        };
        for entry in rd.flatten() {
            let ep = entry.path();
            let meta = if follow {
                std::fs::metadata(&ep)
            } else {
                std::fs::symlink_metadata(&ep)
            };
            let Ok(m) = meta else {
                continue;
            };
            if m.is_dir() {
                walk(&ep, depth + 1, follow, total);
            } else if m.is_file() {
                *total += m.len();
            }
        }
    }
    let mut total = 0u64;
    walk(dir, 0, follow_symlinks, &mut total);
    total
}

fn clear_dir_children(dir: &std::path::Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut freed = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let sz = dir_size_bytes(&p, false);
            if std::fs::remove_dir_all(&p).is_ok() {
                freed += sz;
            }
        } else if p.is_file() {
            let sz = std::fs::symlink_metadata(&p).map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(&p).is_ok() {
                freed += sz;
            }
        }
    }
    freed
}

fn query_fs_space(path: &std::path::Path) -> (Option<u64>, Option<u64>) {
    #[cfg(unix)]
    {
        if let Ok(out) = std::process::Command::new("df")
            .args(["-B1", "--output=size,avail"])
            .arg(path)
            .output()
        {
            if out.status.success() {
                let txt = String::from_utf8_lossy(&out.stdout);
                if let Some(line) = txt.lines().nth(1) {
                    let mut parts = line.split_whitespace();
                    let total = parts.next().and_then(|s| s.parse::<u64>().ok());
                    let avail = parts.next().and_then(|s| s.parse::<u64>().ok());
                    return (total, avail);
                }
            }
        }
        (None, None)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        (None, None)
    }
}

pub(crate) fn compute_storage_diagnostics(
    paths: &AppPaths,
    cfg: &AppConfig,
) -> StorageDiagnostics {
    let models_bytes = compute_models_storage(paths, cfg).local_bytes;
    let spill_bytes = dir_size_bytes(&paths.spill_dir, false);
    let cache_bytes = dir_size_bytes(&paths.cache_dir, false);
    let preview_bytes = dir_size_bytes(&paths.live_preview_dir, false);
    let uploads_bytes = dir_size_bytes(&paths.uploads_dir(), false);
    let (disk_total_bytes, disk_avail_bytes) = query_fs_space(&paths.root_dir);
    StorageDiagnostics {
        disk_total_bytes,
        disk_avail_bytes,
        models_bytes,
        spill_bytes,
        cache_bytes,
        preview_bytes,
        uploads_bytes,
        reclaimable_bytes: spill_bytes + cache_bytes + preview_bytes + uploads_bytes,
    }
}

pub(crate) async fn cleanup_temp_caches_impl(
    paths: &AppPaths,
    supervisor: &TelaSupervisor,
    stop_engine_first: bool,
) -> CleanupCachesResult {
    let mut stopped_engine = false;
    let was_running = supervisor.status().await.running;
    if stop_engine_first && was_running {
        supervisor.stop().await;
        stopped_engine = true;
    }
    let still_running = supervisor.status().await.running;
    let mut freed_bytes = 0u64;
    let mut skipped_active_spill = false;
    if still_running {
        skipped_active_spill = dir_size_bytes(&paths.spill_dir, false) > 0;
    } else {
        freed_bytes += clear_dir_children(&paths.spill_dir);
    }
    freed_bytes += clear_dir_children(&paths.cache_dir);
    freed_bytes += clear_dir_children(&paths.live_preview_dir);
    freed_bytes += clear_dir_children(&paths.uploads_dir());
    CleanupCachesResult {
        freed_bytes,
        stopped_engine,
        skipped_active_spill,
    }
}

/// 平台无关的核心命令实现（桌面端 Tauri IPC 与云端 WebUI HTTP 共用同一份业务代码）
pub mod ops {
    use super::*;

    pub async fn get_bootstrap_info(state: &AppState) -> AppResult<BootstrapInfo> {
        let cfg = state.config.read().await.clone();
        let doc = doctor::run_doctor_cached(&state.paths, &cfg).await?;
        let engine = state.supervisor.status().await;
        Ok(BootstrapInfo {
            paths: state.paths.info(&cfg),
            config: cfg,
            media_base_url: state.media_server.base_url.clone(),
            media_token: state.media_server.token.clone(),
            doctor: doc,
            engine,
        })
    }

    pub async fn run_doctor(state: &AppState) -> AppResult<DoctorReport> {
        let cfg = state.config.read().await.clone();
        doctor::run_doctor(&state.paths, &cfg).await
    }

    pub async fn get_config(state: &AppState) -> AppResult<AppConfig> {
        Ok(state.config.read().await.clone())
    }

    pub async fn save_config(state: &AppState, mut config: AppConfig) -> AppResult<AppConfig> {
        {
            let current = state.config.read().await;
            if config.mcp.token.trim().is_empty() && !current.mcp.token.trim().is_empty() {
                config.mcp = current.mcp.clone();
            }
        }
        state.paths.save_config(&config)?;
        *state.config.write().await = config.clone();
        Ok(config)
    }

    pub async fn mcp_get_status(state: &AppState) -> AppResult<McpStatus> {
        Ok(state.mcp_service.status().await)
    }

    pub async fn mcp_set_enabled(state: &AppState, enabled: bool) -> AppResult<McpStatus> {
        state.mcp_service.set_enabled(enabled).await
    }

    pub async fn mcp_set_port(state: &AppState, port: u16) -> AppResult<McpStatus> {
        state.mcp_service.set_port(port).await
    }

    pub async fn mcp_set_access_mode(state: &AppState, access_mode: String) -> AppResult<McpStatus> {
        state.mcp_service.set_access_mode(&access_mode).await
    }

    pub async fn mcp_regenerate_token(state: &AppState) -> AppResult<McpStatus> {
        state.mcp_service.regenerate_token().await
    }

    pub async fn engine_start(state: &AppState) -> AppResult<EngineStatus> {
        let cfg = state.config.read().await.clone();
        state.supervisor.ensure_started(&cfg).await?;
        Ok(state.supervisor.status().await)
    }

    pub async fn engine_restart(state: &AppState) -> AppResult<EngineStatus> {
        let cfg = state.config.read().await.clone();
        state.supervisor.restart(&cfg).await?;
        Ok(state.supervisor.status().await)
    }

    pub async fn engine_stop(state: &AppState) -> AppResult<EngineStatus> {
        state.supervisor.stop().await;
        Ok(state.supervisor.status().await)
    }

    pub async fn engine_status(state: &AppState) -> AppResult<EngineStatus> {
        Ok(state.supervisor.status().await)
    }

    pub async fn engine_free_vram(state: &AppState) -> AppResult<EngineStatus> {
        let _ = state.supervisor.free_vram().await?;
        Ok(state.supervisor.status().await)
    }

    pub async fn list_projects(state: &AppState) -> AppResult<Vec<DirectorProjectSummary>> {
        store::list_projects(&state.paths)
    }

    pub async fn get_project(state: &AppState, project_id: String) -> AppResult<DirectorProject> {
        store::get_project(&state.paths, &project_id)
    }

    pub async fn create_project(
        state: &AppState,
        title: Option<String>,
        template: Option<String>,
        aspect_ratio: Option<String>,
    ) -> AppResult<DirectorProject> {
        store::create_project(
            &state.paths,
            title,
            template.as_deref(),
            aspect_ratio.as_deref(),
        )
    }

    pub async fn rename_project(
        state: &AppState,
        project_id: String,
        title: String,
    ) -> AppResult<DirectorProjectSummary> {
        store::rename_project(&state.paths, &project_id, &title)
    }

    pub async fn duplicate_project(
        state: &AppState,
        project_id: String,
    ) -> AppResult<DirectorProject> {
        store::duplicate_project(&state.paths, &project_id)
    }

    pub async fn open_project_folder(state: &AppState, project_id: String) -> AppResult<()> {
        let dir = store::project_dir(&state.paths, &project_id)?;
        if !dir.exists() {
            return Err(AppError::msg("项目目录不存在"));
        }
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(&dir)
                .spawn()
                .map_err(|e| AppError::msg(format!("打开项目目录失败: {e}")))?;
        }
        Ok(())
    }

    pub async fn save_project(
        state: &AppState,
        project: DirectorProject,
    ) -> AppResult<DirectorProject> {
        store::save_project(&state.paths, project)
    }

    pub async fn delete_project(state: &AppState, project_id: String) -> AppResult<()> {
        store::delete_project(&state.paths, &project_id)
    }

    pub async fn import_project_media(
        state: &AppState,
        project_id: String,
        source_path: String,
        kind: String,
    ) -> AppResult<ImportedMediaResponse> {
        let src = PathBuf::from(&source_path);
        let (rel_path, orig_name) =
            store::import_file_into_project(&state.paths, &project_id, &src, "assets")?;
        state.paths.cleanup_uploaded_temp_file(&src);
        let abs = state.paths.resolve_safe_rel_path(&rel_path)?;

        let mut probed: Option<ProbedVideoInfo> = None;
        let mut thumb_rel_path: Option<String> = None;
        let mut audio_peaks: Option<Vec<f32>> = None;

        if kind == "video" {
            probed = ffmpeg::probe_video(&state.paths, &abs).await.ok();
            let proj_dir = store::project_dir(&state.paths, &project_id)?;
            let stem = abs.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
            let thumb_abs = proj_dir.join("thumbs").join(format!("{stem}.jpg"));
            if ffmpeg::generate_thumbnail(&state.paths, &abs, &thumb_abs)
                .await
                .is_ok()
            {
                thumb_rel_path = state.paths.to_rel_path(&thumb_abs);
            }
        } else if kind == "audio" {
            probed = ffmpeg::probe_video(&state.paths, &abs).await.ok();
            audio_peaks = ffmpeg::extract_audio_peaks(&state.paths, &abs, 96).await.ok();
        }

        let url = state.media_server.media_url(&rel_path);
        let thumb_url = thumb_rel_path
            .as_deref()
            .map(|r| state.media_server.media_url(r));

        Ok(ImportedMediaResponse {
            media: DirectorMediaRef {
                rel_path,
                original_name: Some(orig_name),
                width: probed.as_ref().map(|p| p.width),
                height: probed.as_ref().map(|p| p.height),
                duration_sec: probed.as_ref().map(|p| p.duration_sec),
            },
            url,
            thumb_rel_path,
            thumb_url,
            probed,
            audio_peaks,
        })
    }

    pub async fn probe_project_audio(
        state: &AppState,
        rel_path: String,
    ) -> AppResult<ProbedAudioInfo> {
        let abs = state.paths.resolve_safe_rel_path(&rel_path)?;
        if !abs.is_file() {
            return Err(AppError::msg("音频文件不存在"));
        }
        let info = ffmpeg::probe_video(&state.paths, &abs).await.ok();
        let peaks = ffmpeg::extract_audio_peaks(&state.paths, &abs, 96)
            .await
            .unwrap_or_default();
        let dur = info
            .map(|i| i.duration_sec)
            .filter(|d| *d > 0.05)
            .unwrap_or(5.0);
        Ok(ProbedAudioInfo {
            duration_sec: dur,
            peaks,
        })
    }

    pub async fn import_source_clip(
        state: &AppState,
        project_id: String,
        source_path: String,
    ) -> AppResult<DirectorSourceClip> {
        let src = PathBuf::from(&source_path);
        let (rel_path, orig_name) =
            store::import_file_into_project(&state.paths, &project_id, &src, "assets")?;
        state.paths.cleanup_uploaded_temp_file(&src);
        let abs = state.paths.resolve_safe_rel_path(&rel_path)?;
        let info = ffmpeg::probe_video(&state.paths, &abs).await?;

        Ok(DirectorSourceClip {
            id: format!("clip_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
            rel_path,
            original_name: Some(orig_name),
            width: info.width,
            height: info.height,
            fps: info.fps,
            duration_sec: info.duration_sec,
            frame_count: info.frame_count,
            has_audio: info.has_audio,
        })
    }

    pub async fn save_shot_mask_png(
        state: &AppState,
        project_id: String,
        png_bytes: Vec<u8>,
    ) -> AppResult<String> {
        if png_bytes.is_empty() {
            return Err(AppError::msg("蒙版图像数据为空"));
        }
        store::save_raw_png_into_project(&state.paths, &project_id, "masks", "mask", &png_bytes)
    }

    pub async fn remove_project_file(
        state: &AppState,
        project_id: String,
        rel_path: String,
    ) -> AppResult<()> {
        store::remove_project_rel_file(&state.paths, &project_id, &rel_path);
        Ok(())
    }

    pub async fn delete_shot_take(
        state: &AppState,
        project_id: String,
        shot_id: String,
        take_id: String,
    ) -> AppResult<DirectorProject> {
        store::delete_take(&state.paths, &project_id, &shot_id, &take_id)
    }

    pub async fn capture_video_frame(
        state: &AppState,
        project_id: String,
        video_rel_path: String,
        time_sec: f64,
    ) -> AppResult<ImportedMediaResponse> {
        let vid_abs = state.paths.resolve_safe_rel_path(&video_rel_path)?;
        let proj_dir = store::project_dir(&state.paths, &project_id)?;
        let uid = &uuid::Uuid::new_v4().simple().to_string()[..10];
        let out_png = proj_dir.join("assets").join(format!("frame_{uid}.png"));
        ffmpeg::capture_frame(&state.paths, &vid_abs, time_sec, &out_png).await?;

        let rel_path = state
            .paths
            .to_rel_path(&out_png)
            .ok_or_else(|| AppError::msg("无法计算截帧路径"))?;
        let url = state.media_server.media_url(&rel_path);
        Ok(ImportedMediaResponse {
            media: DirectorMediaRef {
                rel_path,
                original_name: Some(format!("截帧_{:.1}s.png", time_sec.max(0.0))),
                width: None,
                height: None,
                duration_sec: None,
            },
            url,
            thumb_rel_path: None,
            thumb_url: None,
            probed: None,
            audio_peaks: None,
        })
    }

    pub async fn extract_video_audio(
        state: &AppState,
        project_id: String,
        video_rel_path: String,
    ) -> AppResult<ImportedMediaResponse> {
        let vid_abs = state.paths.resolve_safe_rel_path(&video_rel_path)?;
        let proj_dir = store::project_dir(&state.paths, &project_id)?;
        let uid = &uuid::Uuid::new_v4().simple().to_string()[..10];
        let out_wav = proj_dir.join("assets").join(format!("audio_{uid}.wav"));
        ffmpeg::extract_audio(&state.paths, &vid_abs, &out_wav).await?;

        let probed = ffmpeg::probe_video(&state.paths, &out_wav).await.ok();
        let audio_peaks = ffmpeg::extract_audio_peaks(&state.paths, &out_wav, 96).await.ok();

        let rel_path = state
            .paths
            .to_rel_path(&out_wav)
            .ok_or_else(|| AppError::msg("无法计算音轨路径"))?;
        let url = state.media_server.media_url(&rel_path);
        Ok(ImportedMediaResponse {
            media: DirectorMediaRef {
                rel_path,
                original_name: Some("提取音轨.wav".to_string()),
                width: None,
                height: None,
                duration_sec: probed.as_ref().map(|p| p.duration_sec),
            },
            url,
            thumb_rel_path: None,
            thumb_url: None,
            probed,
            audio_peaks,
        })
    }

    pub async fn detect_video_scenes(
        state: &AppState,
        video_rel_path: String,
        threshold: Option<f64>,
        min_scene_sec: Option<f64>,
    ) -> AppResult<DetectShotsResponse> {
        let vid_abs = state.paths.resolve_safe_rel_path(&video_rel_path)?;
        ffmpeg::detect_scenes(
            &state.paths,
            &vid_abs,
            threshold.unwrap_or(0.32),
            min_scene_sec.unwrap_or(1.5),
        )
        .await
    }

    pub async fn export_project_movie(
        state: &AppState,
        project_id: String,
        out_path: Option<String>,
        scale_mode: Option<String>,
        mute_audio: Option<bool>,
    ) -> AppResult<String> {
        let submitted_at = store::now_ms();
        let started = std::time::Instant::now();
        let project = store::get_project(&state.paths, &project_id)?;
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
                if let Ok(abs) = state.paths.resolve_safe_rel_path(&take.rel_path) {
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

        let (base_w, base_h) = crate::tela::compiler::compute_canvas_dimensions(
            &project.canvas.aspect_ratio,
            project.canvas.megapixels,
            project.canvas.custom_width,
            project.canvas.custom_height,
        );

        let (w, h) = match scale_mode.as_deref().unwrap_or("native") {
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
                state.paths.outputs_dir.join(format!(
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
        if !mute_audio.unwrap_or(false) {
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
                    if let Ok(abs) = state.paths.resolve_safe_rel_path(&clip.rel_path) {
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

        let refs: Vec<&std::path::Path> = clip_paths.iter().map(|p| p.as_path()).collect();
        ffmpeg::export_movie(
            &state.paths,
            &refs,
            w,
            h,
            project.canvas.fps,
            mute_audio.unwrap_or(false),
            project.video_track_muted,
            project.video_track_volume,
            &extra_audio_clips,
            &target,
        )
        .await?;

        let probed = ffmpeg::probe_video(&state.paths, &target).await.ok();
        let out_rel = state.paths.to_rel_path(&target);
        let _ = history::record_generation(
            Some(&state.events),
            &state.paths,
            GenerationRecord {
                id: history::new_record_id(),
                source: "director_export".into(),
                source_label: history::source_label_for("director_export").into(),
                media_kind: "video".into(),
                task_kind: "export".into(),
                task_label: history::task_label_for("export").into(),
                status: "succeeded".into(),
                submitted_at,
                finished_at: store::now_ms(),
                duration_ms: started.elapsed().as_millis() as i64,
                project_id: Some(project.id.clone()),
                project_title: Some(project.title.clone()),
                shot_id: None,
                shot_title: None,
                take_id: None,
                quick_item_id: None,
                prompt: format!(
                    "{}（{} 个分镜合并成片）",
                    project.title,
                    clip_paths.len()
                ),
                negative_prompt: None,
                model: Some("FFmpeg 多轨混音封装".into()),
                preset: scale_mode.clone().or_else(|| Some("native".into())),
                aspect_ratio: Some(project.canvas.aspect_ratio.clone()),
                width: probed.as_ref().map(|p| p.width).or(Some(w)),
                height: probed.as_ref().map(|p| p.height).or(Some(h)),
                media_duration_sec: probed.as_ref().map(|p| p.duration_sec),
                fps: Some(project.canvas.fps),
                frames: None,
                steps: None,
                cfg: None,
                sampler: None,
                seed: None,
                audio_mode: Some(
                    if mute_audio.unwrap_or(false) {
                        "mute"
                    } else {
                        "mix"
                    }
                    .into(),
                ),
                upscaler: None,
                ref_mode: None,
                first_frame_rel: None,
                last_frame_rel: None,
                ref_image_rels: Vec::new(),
                ref_video_rels: Vec::new(),
                ref_audio_rels: Vec::new(),
                source_rel_path: None,
                output_rel_path: out_rel,
                output_abs_path: Some(target.to_string_lossy().to_string()),
                thumb_rel_path: None,
                file_size_bytes: history::file_size_of_path(&target),
                execution_path: Some("ffmpeg".into()),
                error: None,
                extra_params: serde_json::json!({
                    "clipCount": clip_paths.len(),
                    "mixedAudioClipCount": extra_audio_clips.len(),
                    "scaleMode": scale_mode.unwrap_or_else(|| "native".into()),
                    "muteAudio": mute_audio.unwrap_or(false),
                }),
            },
        );

        Ok(target.to_string_lossy().to_string())
    }

    pub async fn export_project_pack(
        state: &AppState,
        project_id: String,
        out_zip_path: String,
    ) -> AppResult<String> {
        let trimmed = out_zip_path.trim();
        let dest = if trimmed.is_empty() || trimmed.starts_with("__web_auto__") {
            let proj = store::get_project(&state.paths, &project_id)?;
            let safe_title: String = proj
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
            state.paths.outputs_dir.join(format!(
                "{}_{}.mmxpack.zip",
                if safe_title.is_empty() {
                    "project"
                } else {
                    &safe_title
                },
                ts
            ))
        } else {
            PathBuf::from(trimmed)
        };
        store::export_project_pack(&state.paths, &project_id, &dest)?;
        Ok(dest.to_string_lossy().to_string())
    }

    pub async fn import_project_pack(
        state: &AppState,
        zip_path: String,
    ) -> AppResult<DirectorProject> {
        let p = PathBuf::from(zip_path);
        let res = store::import_project_pack(&state.paths, &p);
        state.paths.cleanup_uploaded_temp_file(&p);
        res
    }

    pub async fn run_director_shot(
        state: &AppState,
        project_id: String,
        shot_id: String,
    ) -> AppResult<DirectorProject> {
        let cfg = state.config.read().await.clone();
        client::render_director_shot(
            &state.events,
            &state.paths,
            &state.media_server,
            &state.supervisor,
            &state.render_ctrl,
            &cfg,
            &project_id,
            &shot_id,
        )
        .await
    }

    pub async fn run_director_batch(
        state: &AppState,
        project_id: String,
        shot_ids: Vec<String>,
    ) -> AppResult<DirectorProject> {
        let cfg = state.config.read().await.clone();
        let mut latest = store::get_project(&state.paths, &project_id)?;
        for (idx, sid) in shot_ids.into_iter().enumerate() {
            if idx > 0 && state.render_ctrl.is_cancelled() {
                break;
            }
            latest = client::render_director_shot(
                &state.events,
                &state.paths,
                &state.media_server,
                &state.supervisor,
                &state.render_ctrl,
                &cfg,
                &project_id,
                &sid,
            )
            .await?;
        }
        Ok(latest)
    }

    pub async fn cancel_render_jobs(state: &AppState) -> AppResult<()> {
        if let Some(job_id) = state.render_ctrl.cancel().await {
            if let Some((port, api_key)) = state.supervisor.connection_info().await {
                let url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
                let _ = state
                    .supervisor
                    .http()
                    .delete(&url)
                    .header("Authorization", format!("Bearer {api_key}"))
                    .send()
                    .await;
            }
        }
        Ok(())
    }

    pub async fn upscale_shot_take(
        state: &AppState,
        project_id: String,
        shot_id: String,
        take_id: String,
        upscaler: String,
    ) -> AppResult<DirectorProject> {
        let cfg = state.config.read().await.clone();
        client::upscale_shot_take(
            &state.events,
            &state.paths,
            &state.media_server,
            &state.supervisor,
            &state.render_ctrl,
            &cfg,
            &project_id,
            &shot_id,
            &take_id,
            &upscaler,
        )
        .await
    }

    pub async fn generate_workshop_image(
        state: &AppState,
        request: WorkshopImageRequest,
    ) -> AppResult<WorkshopImageResponse> {
        let cfg = state.config.read().await.clone();
        client::generate_workshop_image(
            Some(&state.events),
            &state.paths,
            &state.media_server,
            &state.supervisor,
            &state.render_ctrl,
            &cfg,
            request,
        )
        .await
    }

    pub async fn create_refmod(
        state: &AppState,
        name: String,
        ref_rel_paths: Vec<String>,
        description: Option<String>,
    ) -> AppResult<String> {
        let cfg = state.config.read().await.clone();
        client::create_refmod(
            &state.paths,
            &state.render_ctrl,
            &cfg,
            &name,
            &ref_rel_paths,
            description.as_deref(),
        )
        .await
    }

    pub async fn list_refmods(state: &AppState) -> AppResult<Vec<String>> {
        let cfg = state.config.read().await.clone();
        state.supervisor.list_refmods(&cfg).await
    }

    pub async fn delete_refmod(state: &AppState, name: String) -> AppResult<()> {
        client::delete_refmod(&state.paths, &name)
    }

    pub async fn list_model_packs(state: &AppState) -> AppResult<Vec<ModelPackInfo>> {
        let cfg = state.config.read().await.clone();
        let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
        let rec_id = doc
            .as_ref()
            .map(|d| d.recommendation.recommended_pack_id.as_str())
            .unwrap_or("video_core_int4");
        Ok(build_model_packs(&state.paths, &cfg, rec_id))
    }

    pub async fn download_model_pack(state: &AppState, pack_id: String) -> AppResult<()> {
        let cfg = state.config.read().await.clone();
        let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
        let rec_id = doc
            .as_ref()
            .map(|d| d.recommendation.recommended_pack_id.as_str())
            .unwrap_or("video_core_int4");
        state
            .downloader
            .download_pack(&state.events, &state.paths, &cfg, &pack_id, rec_id)
            .await
    }

    pub async fn download_model_file(
        state: &AppState,
        pack_id: String,
        file_id: String,
    ) -> AppResult<()> {
        let cfg = state.config.read().await.clone();
        let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
        let rec_id = doc
            .as_ref()
            .map(|d| d.recommendation.recommended_pack_id.as_str())
            .unwrap_or("video_core_int4");
        state
            .downloader
            .download_pack_file(
                &state.events,
                &state.paths,
                &cfg,
                &pack_id,
                &file_id,
                rec_id,
            )
            .await
    }

    pub async fn cancel_model_download(state: &AppState, pack_id: String) -> AppResult<()> {
        state.downloader.cancel(&pack_id).await;
        Ok(())
    }

    pub async fn delete_model_file(state: &AppState, dest_rel: String) -> AppResult<()> {
        delete_local_model_file(&state.paths, &dest_rel)
    }

    pub async fn get_models_storage_summary(state: &AppState) -> AppResult<ModelsStorageSummary> {
        let cfg = state.config.read().await.clone();
        Ok(compute_models_storage(&state.paths, &cfg))
    }

    pub async fn get_storage_diagnostics(state: &AppState) -> AppResult<StorageDiagnostics> {
        let cfg = state.config.read().await.clone();
        Ok(compute_storage_diagnostics(&state.paths, &cfg))
    }

    pub async fn cleanup_temp_caches(
        state: &AppState,
        stop_engine_first: Option<bool>,
    ) -> AppResult<CleanupCachesResult> {
        Ok(cleanup_temp_caches_impl(
            &state.paths,
            &state.supervisor,
            stop_engine_first.unwrap_or(false),
        )
        .await)
    }

    pub async fn browse_server_dir(
        state: &AppState,
        path: Option<String>,
    ) -> AppResult<ServerDirListing> {
        let mut presets: Vec<ServerDirEntry> = Vec::new();
        let candidate_presets: Vec<(&str, PathBuf)> = vec![
            ("工作根目录", state.paths.root_dir.clone()),
            ("本地模型目录", state.paths.models_dir.clone()),
            ("云盘 /root/cloud", PathBuf::from("/root/cloud")),
            ("云盘模型 /root/cloud/models", PathBuf::from("/root/cloud/models")),
            ("共享空间 /root", PathBuf::from("/root")),
        ];
        for (label, p) in candidate_presets {
            if p.is_dir() {
                presets.push(ServerDirEntry {
                    name: label.to_string(),
                    path: p.to_string_lossy().to_string(),
                });
            }
        }

        let target = path
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if PathBuf::from("/root/cloud").is_dir() {
                    PathBuf::from("/root/cloud")
                } else {
                    state.paths.root_dir.clone()
                }
            });

        if !target.is_dir() {
            return Err(AppError::msg(format!("目录不存在: {}", target.display())));
        }

        let canon = target.canonicalize().unwrap_or(target);
        let parent = canon
            .parent()
            .filter(|p| *p != canon.as_path())
            .map(|p| p.to_string_lossy().to_string());

        let mut dirs: Vec<ServerDirEntry> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&canon) {
            for entry in rd.flatten() {
                let ep = entry.path();
                let Ok(meta) = std::fs::metadata(&ep) else {
                    continue;
                };
                if !meta.is_dir() {
                    continue;
                }
                let Some(name) = ep.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                dirs.push(ServerDirEntry {
                    name: name.to_string(),
                    path: ep.to_string_lossy().to_string(),
                });
            }
        }
        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        dirs.truncate(200);

        Ok(ServerDirListing {
            current: canon.to_string_lossy().to_string(),
            parent,
            dirs,
            presets,
        })
    }

    pub async fn read_license_notices(state: &AppState) -> AppResult<LicenseBundle> {
        let tela_lic = std::fs::read_to_string(state.paths.tela_runtime_dir.join("LICENSE"))
            .unwrap_or_else(|_| "Sfumato AI — Tela (Business Source License 1.1)".to_string());
        let notices = std::fs::read_to_string(
            state
                .paths
                .tela_runtime_dir
                .join("THIRD_PARTY_NOTICES.txt"),
        )
        .unwrap_or_else(|_| {
            "包含 NVIDIA CUDA Runtime、FFmpeg (LGPL-2.1)、Qwen2 Tokenizer (Apache-2.0)。".to_string()
        });
        Ok(LicenseBundle {
            tela_license: tela_lic,
            third_party_notices: notices,
        })
    }

    pub async fn open_path_in_os(path: String) -> AppResult<()> {
        let p = PathBuf::from(path.trim());
        if !p.exists() {
            return Err(AppError::msg("目标路径不存在"));
        }
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(&p)
                .spawn()
                .map_err(|e| AppError::msg(format!("打开目录失败: {e}")))?;
        }
        Ok(())
    }

    pub async fn reveal_path_in_os(path: String) -> AppResult<()> {
        let p = PathBuf::from(path.trim());
        if !p.exists() {
            return Err(AppError::msg("目标文件不存在"));
        }
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", p.display()))
                .spawn()
                .map_err(|e| AppError::msg(format!("定位文件失败: {e}")))?;
        }
        Ok(())
    }

    pub async fn reveal_project_file(state: &AppState, rel_path: String) -> AppResult<()> {
        let abs = state.paths.resolve_safe_rel_path(&rel_path)?;
        if !abs.exists() {
            return Err(AppError::msg("目标文件不存在"));
        }
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", abs.display()))
                .spawn()
                .map_err(|e| AppError::msg(format!("定位文件失败: {e}")))?;
        }
        Ok(())
    }

    pub async fn list_history_assets(
        state: &AppState,
        limit: Option<usize>,
    ) -> AppResult<Vec<HistoryAssetItem>> {
        use std::collections::HashSet;

        let max_items = limit.unwrap_or(120).clamp(10, 400);
        let mut items: Vec<HistoryAssetItem> = Vec::new();
        let mut seen_rel: HashSet<String> = HashSet::new();

        let mut push_if_exists = |rel: String,
                                  thumb: Option<String>,
                                  media_type: &str,
                                  filename: String,
                                  source_label: &str,
                                  subtitle: Option<String>,
                                  created_at: i64| {
            let norm = rel.trim().replace('\\', "/");
            if norm.is_empty() || seen_rel.contains(&norm) {
                return;
            }
            let Ok(abs) = state.paths.resolve_safe_rel_path(&norm) else {
                return;
            };
            if !abs.is_file() {
                return;
            }
            seen_rel.insert(norm.clone());
            let valid_thumb = thumb.and_then(|t| {
                let tn = t.trim().replace('\\', "/");
                state
                    .paths
                    .resolve_safe_rel_path(&tn)
                    .ok()
                    .filter(|p| p.is_file())
                    .map(|_| tn)
            });
            items.push(HistoryAssetItem {
                id: format!("hist_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
                media_type: media_type.to_string(),
                rel_path: norm,
                thumb_rel_path: valid_thumb,
                filename,
                source_label: source_label.to_string(),
                subtitle,
                created_at,
            });
        };

        if let Ok(quick_items) = quick_lab::list_history(&state.paths) {
            for q in quick_items {
                let is_img = q.kind == "image"
                    || matches!(
                        std::path::Path::new(&q.rel_path)
                            .extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            .as_deref(),
                        Some("png" | "jpg" | "jpeg" | "webp" | "bmp")
                    );
                let mtype = if is_img { "image" } else { "video" };
                let src_label = match q.kind.as_str() {
                    "image" => "快速静帧",
                    "upscale" => "超清放大",
                    _ => "快速视频",
                };
                let fname = if q.prompt.trim().is_empty() {
                    q.rel_path
                        .rsplit('/')
                        .next()
                        .unwrap_or("quick_output")
                        .to_string()
                } else {
                    q.prompt.chars().take(28).collect()
                };
                push_if_exists(
                    q.rel_path,
                    q.thumb_rel_path,
                    mtype,
                    fname,
                    src_label,
                    q.model,
                    q.created_at,
                );
            }
        }

        if let Ok(summaries) = store::list_projects(&state.paths) {
            for sum in summaries {
                let Ok(proj) = store::get_project(&state.paths, &sum.id) else {
                    continue;
                };
                for shot in &proj.shots {
                    for take in &shot.takes {
                        let fname = format!("{} · {}", proj.title, shot.title);
                        push_if_exists(
                            take.rel_path.clone(),
                            take.thumb_rel_path.clone(),
                            "video",
                            fname,
                            "分镜成片",
                            take.preset.clone(),
                            take.created_at,
                        );
                    }
                }
                for img in &proj.shared.images {
                    push_if_exists(
                        img.rel_path.clone(),
                        None,
                        "image",
                        img.alias.clone().if_empty_or(|| {
                            img.original_name
                                .clone()
                                .unwrap_or_else(|| "项目图片".into())
                        }),
                        "剧组图片",
                        Some(proj.title.clone()),
                        proj.updated_at,
                    );
                }
                for vid in &proj.shared.videos {
                    push_if_exists(
                        vid.rel_path.clone(),
                        vid.thumb_rel_path.clone(),
                        "video",
                        vid.alias.clone().if_empty_or(|| {
                            vid.original_name
                                .clone()
                                .unwrap_or_else(|| "项目视频".into())
                        }),
                        "剧组视频",
                        Some(proj.title.clone()),
                        proj.updated_at,
                    );
                }
                for aud in &proj.shared.audios {
                    push_if_exists(
                        aud.rel_path.clone(),
                        None,
                        "audio",
                        aud.alias.clone().if_empty_or(|| {
                            aud.original_name
                                .clone()
                                .unwrap_or_else(|| "项目音频".into())
                        }),
                        "剧组音频",
                        Some(proj.title.clone()),
                        proj.updated_at,
                    );
                }
                if let Ok(pdir) = store::project_dir(&state.paths, &proj.id) {
                    let assets_dir = pdir.join("assets");
                    if let Ok(entries) = std::fs::read_dir(&assets_dir) {
                        for entry in entries.flatten() {
                            let p = entry.path();
                            if !p.is_file() {
                                continue;
                            }
                            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                                continue;
                            };
                            let lower = name.to_ascii_lowercase();
                            let (mtype, label) =
                                if lower.starts_with("workshop_") && lower.ends_with(".png") {
                                    ("image", "工作坊生图")
                                } else if lower.starts_with("frame_") && lower.ends_with(".png") {
                                    ("image", "视频截帧")
                                } else if lower.starts_with("audio_")
                                    && (lower.ends_with(".wav") || lower.ends_with(".mp3"))
                                {
                                    ("audio", "提取音轨")
                                } else {
                                    continue;
                                };
                            let mtime = entry
                                .metadata()
                                .ok()
                                .and_then(|m| m.modified().ok())
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(proj.updated_at);
                            if let Some(rel) = state.paths.to_rel_path(&p) {
                                push_if_exists(
                                    rel,
                                    None,
                                    mtype,
                                    name.to_string(),
                                    label,
                                    Some(proj.title.clone()),
                                    mtime,
                                );
                            }
                        }
                    }
                }
            }
        }

        if let Ok(entries) = std::fs::read_dir(&state.paths.outputs_dir) {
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
                if let Some(rel) = state.paths.to_rel_path(&p) {
                    push_if_exists(rel, None, "video", name, "导出成片", None, mtime);
                }
            }
        }

        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        items.truncate(max_items);
        Ok(items)
    }

    pub async fn import_project_media_from_rel(
        state: &AppState,
        project_id: String,
        source_rel_path: String,
        kind: String,
    ) -> AppResult<ImportedMediaResponse> {
        let abs_src = state.paths.resolve_safe_rel_path(&source_rel_path)?;
        if !abs_src.is_file() {
            return Err(AppError::msg("目标历史文件不存在"));
        }
        import_project_media(
            state,
            project_id,
            abs_src.to_string_lossy().to_string(),
            kind,
        )
        .await
    }

    pub async fn import_source_clip_from_rel(
        state: &AppState,
        project_id: String,
        source_rel_path: String,
    ) -> AppResult<DirectorSourceClip> {
        let abs_src = state.paths.resolve_safe_rel_path(&source_rel_path)?;
        if !abs_src.is_file() {
            return Err(AppError::msg("目标历史视频不存在"));
        }
        import_source_clip(state, project_id, abs_src.to_string_lossy().to_string()).await
    }

    pub async fn list_quick_outputs(state: &AppState) -> AppResult<Vec<QuickOutputItem>> {
        quick_lab::list_history(&state.paths)
    }

    pub async fn delete_quick_output(state: &AppState, item_id: String) -> AppResult<()> {
        quick_lab::delete_history_item(&state.paths, &item_id)
    }

    pub async fn stage_quick_input(state: &AppState, source_path: String) -> AppResult<String> {
        quick_lab::stage_quick_input(&state.paths, &source_path)
    }

    pub async fn list_generation_history(
        state: &AppState,
        query: Option<GenerationHistoryQuery>,
    ) -> AppResult<GenerationHistoryPage> {
        history::list_history(&state.paths, query)
    }

    pub async fn get_generation_record(
        state: &AppState,
        record_id: String,
    ) -> AppResult<GenerationRecord> {
        history::get_record(&state.paths, &record_id)
    }

    pub async fn delete_generation_record(
        state: &AppState,
        record_id: String,
        delete_file: Option<bool>,
    ) -> AppResult<bool> {
        history::delete_record(
            Some(&state.events),
            &state.paths,
            &record_id,
            delete_file.unwrap_or(false),
        )
    }

    pub async fn clear_failed_generation_records(state: &AppState) -> AppResult<usize> {
        history::clear_failed_records(Some(&state.events), &state.paths)
    }

    pub async fn quick_run_video(
        state: &AppState,
        request: QuickVideoRequest,
    ) -> AppResult<QuickOutputItem> {
        let cfg = state.config.read().await.clone();
        quick_lab::run_quick_video(
            &state.events,
            &state.paths,
            &state.media_server,
            &state.supervisor,
            &state.render_ctrl,
            &cfg,
            request,
        )
        .await
    }

    pub async fn quick_run_image(
        state: &AppState,
        request: QuickImageRequest,
    ) -> AppResult<QuickOutputItem> {
        let cfg = state.config.read().await.clone();
        quick_lab::run_quick_image(
            &state.events,
            &state.paths,
            &state.supervisor,
            &state.render_ctrl,
            &cfg,
            request,
        )
        .await
    }

    pub async fn quick_upscale_video(
        state: &AppState,
        source_path: String,
        upscaler: String,
        prompt: Option<String>,
        denoise: Option<f64>,
        options: Option<quick_lab::QuickUpscaleOptions>,
    ) -> AppResult<QuickOutputItem> {
        let cfg = state.config.read().await.clone();
        let mut opts = options.unwrap_or_default();
        if opts.prompt.is_none() {
            opts.prompt = prompt;
        }
        if opts.denoise.is_none() {
            opts.denoise = denoise;
        }
        quick_lab::run_quick_upscale(
            &state.events,
            &state.paths,
            &state.media_server,
            &state.supervisor,
            &state.render_ctrl,
            &cfg,
            &source_path,
            &upscaler,
            opts,
        )
        .await
    }

    pub async fn promote_quick_to_project(
        state: &AppState,
        item_id: String,
    ) -> AppResult<DirectorProject> {
        quick_lab::promote_to_project(&state.paths, &item_id)
    }
}

trait StrEmptyFallback {
    fn if_empty_or(self, f: impl FnOnce() -> String) -> String;
}

impl StrEmptyFallback for String {
    fn if_empty_or(self, f: impl FnOnce() -> String) -> String {
        if self.trim().is_empty() {
            f()
        } else {
            self
        }
    }
}

#[cfg(feature = "desktop")]
mod tauri_cmds {
    use super::*;
    use tauri::State;

    #[tauri::command]
    pub async fn get_bootstrap_info(state: State<'_, AppState>) -> AppResult<BootstrapInfo> {
        ops::get_bootstrap_info(&state).await
    }
    #[tauri::command]
    pub async fn run_doctor(state: State<'_, AppState>) -> AppResult<DoctorReport> {
        ops::run_doctor(&state).await
    }
    #[tauri::command]
    pub async fn get_config(state: State<'_, AppState>) -> AppResult<AppConfig> {
        ops::get_config(&state).await
    }
    #[tauri::command]
    pub async fn save_config(state: State<'_, AppState>, config: AppConfig) -> AppResult<AppConfig> {
        ops::save_config(&state, config).await
    }
    #[tauri::command]
    pub async fn mcp_get_status(state: State<'_, AppState>) -> AppResult<McpStatus> {
        ops::mcp_get_status(&state).await
    }
    #[tauri::command]
    pub async fn mcp_set_enabled(state: State<'_, AppState>, enabled: bool) -> AppResult<McpStatus> {
        ops::mcp_set_enabled(&state, enabled).await
    }
    #[tauri::command]
    pub async fn mcp_set_port(state: State<'_, AppState>, port: u16) -> AppResult<McpStatus> {
        ops::mcp_set_port(&state, port).await
    }
    #[tauri::command]
    pub async fn mcp_set_access_mode(
        state: State<'_, AppState>,
        access_mode: String,
    ) -> AppResult<McpStatus> {
        ops::mcp_set_access_mode(&state, access_mode).await
    }
    #[tauri::command]
    pub async fn mcp_regenerate_token(state: State<'_, AppState>) -> AppResult<McpStatus> {
        ops::mcp_regenerate_token(&state).await
    }
    #[tauri::command]
    pub async fn engine_start(state: State<'_, AppState>) -> AppResult<EngineStatus> {
        ops::engine_start(&state).await
    }
    #[tauri::command]
    pub async fn engine_restart(state: State<'_, AppState>) -> AppResult<EngineStatus> {
        ops::engine_restart(&state).await
    }
    #[tauri::command]
    pub async fn engine_stop(state: State<'_, AppState>) -> AppResult<EngineStatus> {
        ops::engine_stop(&state).await
    }
    #[tauri::command]
    pub async fn engine_status(state: State<'_, AppState>) -> AppResult<EngineStatus> {
        ops::engine_status(&state).await
    }
    #[tauri::command]
    pub async fn engine_free_vram(state: State<'_, AppState>) -> AppResult<EngineStatus> {
        ops::engine_free_vram(&state).await
    }
    #[tauri::command]
    pub async fn list_projects(state: State<'_, AppState>) -> AppResult<Vec<DirectorProjectSummary>> {
        ops::list_projects(&state).await
    }
    #[tauri::command]
    pub async fn get_project(
        state: State<'_, AppState>,
        project_id: String,
    ) -> AppResult<DirectorProject> {
        ops::get_project(&state, project_id).await
    }
    #[tauri::command]
    pub async fn create_project(
        state: State<'_, AppState>,
        title: Option<String>,
        template: Option<String>,
        aspect_ratio: Option<String>,
    ) -> AppResult<DirectorProject> {
        ops::create_project(&state, title, template, aspect_ratio).await
    }
    #[tauri::command]
    pub async fn rename_project(
        state: State<'_, AppState>,
        project_id: String,
        title: String,
    ) -> AppResult<DirectorProjectSummary> {
        ops::rename_project(&state, project_id, title).await
    }
    #[tauri::command]
    pub async fn duplicate_project(
        state: State<'_, AppState>,
        project_id: String,
    ) -> AppResult<DirectorProject> {
        ops::duplicate_project(&state, project_id).await
    }
    #[tauri::command]
    pub async fn open_project_folder(
        state: State<'_, AppState>,
        project_id: String,
    ) -> AppResult<()> {
        ops::open_project_folder(&state, project_id).await
    }
    #[tauri::command]
    pub async fn save_project(
        state: State<'_, AppState>,
        project: DirectorProject,
    ) -> AppResult<DirectorProject> {
        ops::save_project(&state, project).await
    }
    #[tauri::command]
    pub async fn delete_project(state: State<'_, AppState>, project_id: String) -> AppResult<()> {
        ops::delete_project(&state, project_id).await
    }
    #[tauri::command]
    pub async fn import_project_media(
        state: State<'_, AppState>,
        project_id: String,
        source_path: String,
        kind: String,
    ) -> AppResult<ImportedMediaResponse> {
        ops::import_project_media(&state, project_id, source_path, kind).await
    }
    #[tauri::command]
    pub async fn import_project_media_from_rel(
        state: State<'_, AppState>,
        project_id: String,
        source_rel_path: String,
        kind: String,
    ) -> AppResult<ImportedMediaResponse> {
        ops::import_project_media_from_rel(&state, project_id, source_rel_path, kind).await
    }
    #[tauri::command]
    pub async fn probe_project_audio(
        state: State<'_, AppState>,
        rel_path: String,
    ) -> AppResult<ProbedAudioInfo> {
        ops::probe_project_audio(&state, rel_path).await
    }
    #[tauri::command]
    pub async fn import_source_clip(
        state: State<'_, AppState>,
        project_id: String,
        source_path: String,
    ) -> AppResult<DirectorSourceClip> {
        ops::import_source_clip(&state, project_id, source_path).await
    }
    #[tauri::command]
    pub async fn import_source_clip_from_rel(
        state: State<'_, AppState>,
        project_id: String,
        source_rel_path: String,
    ) -> AppResult<DirectorSourceClip> {
        ops::import_source_clip_from_rel(&state, project_id, source_rel_path).await
    }
    #[tauri::command]
    pub async fn list_history_assets(
        state: State<'_, AppState>,
        limit: Option<usize>,
    ) -> AppResult<Vec<HistoryAssetItem>> {
        ops::list_history_assets(&state, limit).await
    }
    #[tauri::command]
    pub async fn save_shot_mask_png(
        state: State<'_, AppState>,
        project_id: String,
        png_bytes: Vec<u8>,
    ) -> AppResult<String> {
        ops::save_shot_mask_png(&state, project_id, png_bytes).await
    }
    #[tauri::command]
    pub async fn remove_project_file(
        state: State<'_, AppState>,
        project_id: String,
        rel_path: String,
    ) -> AppResult<()> {
        ops::remove_project_file(&state, project_id, rel_path).await
    }
    #[tauri::command]
    pub async fn delete_shot_take(
        state: State<'_, AppState>,
        project_id: String,
        shot_id: String,
        take_id: String,
    ) -> AppResult<DirectorProject> {
        ops::delete_shot_take(&state, project_id, shot_id, take_id).await
    }
    #[tauri::command]
    pub async fn capture_video_frame(
        state: State<'_, AppState>,
        project_id: String,
        video_rel_path: String,
        time_sec: f64,
    ) -> AppResult<ImportedMediaResponse> {
        ops::capture_video_frame(&state, project_id, video_rel_path, time_sec).await
    }
    #[tauri::command]
    pub async fn extract_video_audio(
        state: State<'_, AppState>,
        project_id: String,
        video_rel_path: String,
    ) -> AppResult<ImportedMediaResponse> {
        ops::extract_video_audio(&state, project_id, video_rel_path).await
    }
    #[tauri::command]
    pub async fn detect_video_scenes(
        state: State<'_, AppState>,
        video_rel_path: String,
        threshold: Option<f64>,
        min_scene_sec: Option<f64>,
    ) -> AppResult<DetectShotsResponse> {
        ops::detect_video_scenes(&state, video_rel_path, threshold, min_scene_sec).await
    }
    #[tauri::command]
    pub async fn export_project_movie(
        state: State<'_, AppState>,
        project_id: String,
        out_path: Option<String>,
        scale_mode: Option<String>,
        mute_audio: Option<bool>,
    ) -> AppResult<String> {
        ops::export_project_movie(&state, project_id, out_path, scale_mode, mute_audio).await
    }
    #[tauri::command]
    pub async fn export_project_pack(
        state: State<'_, AppState>,
        project_id: String,
        out_zip_path: String,
    ) -> AppResult<String> {
        ops::export_project_pack(&state, project_id, out_zip_path).await
    }
    #[tauri::command]
    pub async fn import_project_pack(
        state: State<'_, AppState>,
        zip_path: String,
    ) -> AppResult<DirectorProject> {
        ops::import_project_pack(&state, zip_path).await
    }
    #[tauri::command]
    pub async fn run_director_shot(
        state: State<'_, AppState>,
        project_id: String,
        shot_id: String,
    ) -> AppResult<DirectorProject> {
        ops::run_director_shot(&state, project_id, shot_id).await
    }
    #[tauri::command]
    pub async fn run_director_batch(
        state: State<'_, AppState>,
        project_id: String,
        shot_ids: Vec<String>,
    ) -> AppResult<DirectorProject> {
        ops::run_director_batch(&state, project_id, shot_ids).await
    }
    #[tauri::command]
    pub async fn cancel_render_jobs(state: State<'_, AppState>) -> AppResult<()> {
        ops::cancel_render_jobs(&state).await
    }
    #[tauri::command]
    pub async fn upscale_shot_take(
        state: State<'_, AppState>,
        project_id: String,
        shot_id: String,
        take_id: String,
        upscaler: String,
    ) -> AppResult<DirectorProject> {
        ops::upscale_shot_take(&state, project_id, shot_id, take_id, upscaler).await
    }
    #[tauri::command]
    pub async fn generate_workshop_image(
        state: State<'_, AppState>,
        request: WorkshopImageRequest,
    ) -> AppResult<WorkshopImageResponse> {
        ops::generate_workshop_image(&state, request).await
    }
    #[tauri::command]
    pub async fn create_refmod(
        state: State<'_, AppState>,
        name: String,
        ref_rel_paths: Vec<String>,
        description: Option<String>,
    ) -> AppResult<String> {
        ops::create_refmod(&state, name, ref_rel_paths, description).await
    }
    #[tauri::command]
    pub async fn list_refmods(state: State<'_, AppState>) -> AppResult<Vec<String>> {
        ops::list_refmods(&state).await
    }
    #[tauri::command]
    pub async fn delete_refmod(state: State<'_, AppState>, name: String) -> AppResult<()> {
        ops::delete_refmod(&state, name).await
    }
    #[tauri::command]
    pub async fn list_model_packs(state: State<'_, AppState>) -> AppResult<Vec<ModelPackInfo>> {
        ops::list_model_packs(&state).await
    }
    #[tauri::command]
    pub async fn download_model_pack(state: State<'_, AppState>, pack_id: String) -> AppResult<()> {
        ops::download_model_pack(&state, pack_id).await
    }
    #[tauri::command]
    pub async fn download_model_file(
        state: State<'_, AppState>,
        pack_id: String,
        file_id: String,
    ) -> AppResult<()> {
        ops::download_model_file(&state, pack_id, file_id).await
    }
    #[tauri::command]
    pub async fn cancel_model_download(
        state: State<'_, AppState>,
        pack_id: String,
    ) -> AppResult<()> {
        ops::cancel_model_download(&state, pack_id).await
    }
    #[tauri::command]
    pub async fn delete_model_file(state: State<'_, AppState>, dest_rel: String) -> AppResult<()> {
        ops::delete_model_file(&state, dest_rel).await
    }
    #[tauri::command]
    pub async fn get_models_storage_summary(
        state: State<'_, AppState>,
    ) -> AppResult<ModelsStorageSummary> {
        ops::get_models_storage_summary(&state).await
    }
    #[tauri::command]
    pub async fn get_storage_diagnostics(
        state: State<'_, AppState>,
    ) -> AppResult<StorageDiagnostics> {
        ops::get_storage_diagnostics(&state).await
    }
    #[tauri::command]
    pub async fn cleanup_temp_caches(
        state: State<'_, AppState>,
        stop_engine_first: Option<bool>,
    ) -> AppResult<CleanupCachesResult> {
        ops::cleanup_temp_caches(&state, stop_engine_first).await
    }
    #[tauri::command]
    pub async fn browse_server_dir(
        state: State<'_, AppState>,
        path: Option<String>,
    ) -> AppResult<ServerDirListing> {
        ops::browse_server_dir(&state, path).await
    }
    #[tauri::command]
    pub async fn read_license_notices(state: State<'_, AppState>) -> AppResult<LicenseBundle> {
        ops::read_license_notices(&state).await
    }
    #[tauri::command]
    pub async fn open_path_in_os(path: String) -> AppResult<()> {
        ops::open_path_in_os(path).await
    }
    #[tauri::command]
    pub async fn reveal_path_in_os(path: String) -> AppResult<()> {
        ops::reveal_path_in_os(path).await
    }
    #[tauri::command]
    pub async fn reveal_project_file(
        state: State<'_, AppState>,
        rel_path: String,
    ) -> AppResult<()> {
        ops::reveal_project_file(&state, rel_path).await
    }
    #[tauri::command]
    pub async fn list_quick_outputs(state: State<'_, AppState>) -> AppResult<Vec<QuickOutputItem>> {
        ops::list_quick_outputs(&state).await
    }
    #[tauri::command]
    pub async fn delete_quick_output(state: State<'_, AppState>, item_id: String) -> AppResult<()> {
        ops::delete_quick_output(&state, item_id).await
    }
    #[tauri::command]
    pub async fn stage_quick_input(
        state: State<'_, AppState>,
        source_path: String,
    ) -> AppResult<String> {
        ops::stage_quick_input(&state, source_path).await
    }
    #[tauri::command]
    pub async fn list_generation_history(
        state: State<'_, AppState>,
        query: Option<GenerationHistoryQuery>,
    ) -> AppResult<GenerationHistoryPage> {
        ops::list_generation_history(&state, query).await
    }
    #[tauri::command]
    pub async fn get_generation_record(
        state: State<'_, AppState>,
        record_id: String,
    ) -> AppResult<GenerationRecord> {
        ops::get_generation_record(&state, record_id).await
    }
    #[tauri::command]
    pub async fn delete_generation_record(
        state: State<'_, AppState>,
        record_id: String,
        delete_file: Option<bool>,
    ) -> AppResult<bool> {
        ops::delete_generation_record(&state, record_id, delete_file).await
    }
    #[tauri::command]
    pub async fn clear_failed_generation_records(state: State<'_, AppState>) -> AppResult<usize> {
        ops::clear_failed_generation_records(&state).await
    }
    #[tauri::command]
    pub async fn quick_run_video(
        state: State<'_, AppState>,
        request: QuickVideoRequest,
    ) -> AppResult<QuickOutputItem> {
        ops::quick_run_video(&state, request).await
    }
    #[tauri::command]
    pub async fn quick_run_image(
        state: State<'_, AppState>,
        request: QuickImageRequest,
    ) -> AppResult<QuickOutputItem> {
        ops::quick_run_image(&state, request).await
    }
    #[tauri::command]
    pub async fn quick_upscale_video(
        state: State<'_, AppState>,
        source_path: String,
        upscaler: String,
        prompt: Option<String>,
        denoise: Option<f64>,
        options: Option<quick_lab::QuickUpscaleOptions>,
    ) -> AppResult<QuickOutputItem> {
        ops::quick_upscale_video(&state, source_path, upscaler, prompt, denoise, options).await
    }
    #[tauri::command]
    pub async fn promote_quick_to_project(
        state: State<'_, AppState>,
        item_id: String,
    ) -> AppResult<DirectorProject> {
        ops::promote_quick_to_project(&state, item_id).await
    }
}

#[cfg(feature = "desktop")]
pub use tauri_cmds::*;
