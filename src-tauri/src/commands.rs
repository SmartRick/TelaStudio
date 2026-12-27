use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, State};
use tokio::sync::RwLock;

use crate::error::{AppError, AppResult};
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

#[tauri::command]
pub async fn get_bootstrap_info(state: State<'_, AppState>) -> AppResult<BootstrapInfo> {
    let cfg = state.config.read().await.clone();
    let doc = doctor::run_doctor(&state.paths, &cfg).await?;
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

#[tauri::command]
pub async fn run_doctor(state: State<'_, AppState>) -> AppResult<DoctorReport> {
    let cfg = state.config.read().await.clone();
    doctor::run_doctor(&state.paths, &cfg).await
}

#[tauri::command]
pub async fn get_config(state: State<'_, AppState>) -> AppResult<AppConfig> {
    Ok(state.config.read().await.clone())
}

#[tauri::command]
pub async fn save_config(state: State<'_, AppState>, mut config: AppConfig) -> AppResult<AppConfig> {
    // 保留运行期管理的 MCP 配置字段，防止普通保存覆盖刚生成的令牌或运行态开关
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

#[tauri::command]
pub async fn mcp_get_status(state: State<'_, AppState>) -> AppResult<McpStatus> {
    Ok(state.mcp_service.status().await)
}

#[tauri::command]
pub async fn mcp_set_enabled(state: State<'_, AppState>, enabled: bool) -> AppResult<McpStatus> {
    state.mcp_service.set_enabled(enabled).await
}

#[tauri::command]
pub async fn mcp_set_port(state: State<'_, AppState>, port: u16) -> AppResult<McpStatus> {
    state.mcp_service.set_port(port).await
}

#[tauri::command]
pub async fn mcp_set_access_mode(
    state: State<'_, AppState>,
    access_mode: String,
) -> AppResult<McpStatus> {
    state.mcp_service.set_access_mode(&access_mode).await
}

#[tauri::command]
pub async fn mcp_regenerate_token(state: State<'_, AppState>) -> AppResult<McpStatus> {
    state.mcp_service.regenerate_token().await
}

#[tauri::command]
pub async fn engine_start(state: State<'_, AppState>) -> AppResult<EngineStatus> {
    let cfg = state.config.read().await.clone();
    state.supervisor.ensure_started(&cfg).await?;
    Ok(state.supervisor.status().await)
}

#[tauri::command]
pub async fn engine_restart(state: State<'_, AppState>) -> AppResult<EngineStatus> {
    let cfg = state.config.read().await.clone();
    state.supervisor.restart(&cfg).await?;
    Ok(state.supervisor.status().await)
}

#[tauri::command]
pub async fn engine_stop(state: State<'_, AppState>) -> AppResult<EngineStatus> {
    state.supervisor.stop().await;
    Ok(state.supervisor.status().await)
}

#[tauri::command]
pub async fn engine_status(state: State<'_, AppState>) -> AppResult<EngineStatus> {
    Ok(state.supervisor.status().await)
}

#[tauri::command]
pub async fn engine_free_vram(state: State<'_, AppState>) -> AppResult<EngineStatus> {
    let _ = state.supervisor.free_vram().await?;
    Ok(state.supervisor.status().await)
}

#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> AppResult<Vec<DirectorProjectSummary>> {
    store::list_projects(&state.paths)
}

#[tauri::command]
pub async fn get_project(state: State<'_, AppState>, project_id: String) -> AppResult<DirectorProject> {
    store::get_project(&state.paths, &project_id)
}

#[tauri::command]
pub async fn create_project(
    state: State<'_, AppState>,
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

#[tauri::command]
pub async fn rename_project(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
) -> AppResult<DirectorProjectSummary> {
    store::rename_project(&state.paths, &project_id, &title)
}

#[tauri::command]
pub async fn duplicate_project(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<DirectorProject> {
    store::duplicate_project(&state.paths, &project_id)
}

#[tauri::command]
pub async fn open_project_folder(state: State<'_, AppState>, project_id: String) -> AppResult<()> {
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

#[tauri::command]
pub async fn save_project(
    state: State<'_, AppState>,
    project: DirectorProject,
) -> AppResult<DirectorProject> {
    store::save_project(&state.paths, project)
}

#[tauri::command]
pub async fn delete_project(state: State<'_, AppState>, project_id: String) -> AppResult<()> {
    store::delete_project(&state.paths, &project_id)
}

#[tauri::command]
pub async fn import_project_media(
    state: State<'_, AppState>,
    project_id: String,
    source_path: String,
    kind: String, // "image" | "video" | "audio"
) -> AppResult<ImportedMediaResponse> {
    let src = PathBuf::from(&source_path);
    let (rel_path, orig_name) =
        store::import_file_into_project(&state.paths, &project_id, &src, "assets")?;
    let abs = state.paths.resolve_safe_rel_path(&rel_path)?;

    let mut probed: Option<ProbedVideoInfo> = None;
    let mut thumb_rel_path: Option<String> = None;
    let mut audio_peaks: Option<Vec<f32>> = None;

    if kind == "video" {
        probed = ffmpeg::probe_video(&state.paths, &abs).await.ok();
        let proj_dir = store::project_dir(&state.paths, &project_id)?;
        let stem = abs
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("clip");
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

#[tauri::command]
pub async fn probe_project_audio(
    state: State<'_, AppState>,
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

#[tauri::command]
pub async fn import_source_clip(
    state: State<'_, AppState>,
    project_id: String,
    source_path: String,
) -> AppResult<DirectorSourceClip> {
    let src = PathBuf::from(&source_path);
    let (rel_path, orig_name) =
        store::import_file_into_project(&state.paths, &project_id, &src, "assets")?;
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

#[tauri::command]
pub async fn save_shot_mask_png(
    state: State<'_, AppState>,
    project_id: String,
    png_bytes: Vec<u8>,
) -> AppResult<String> {
    if png_bytes.is_empty() {
        return Err(AppError::msg("蒙版图像数据为空"));
    }
    store::save_raw_png_into_project(&state.paths, &project_id, "masks", "mask", &png_bytes)
}

#[tauri::command]
pub async fn remove_project_file(
    state: State<'_, AppState>,
    project_id: String,
    rel_path: String,
) -> AppResult<()> {
    store::remove_project_rel_file(&state.paths, &project_id, &rel_path);
    Ok(())
}

#[tauri::command]
pub async fn delete_shot_take(
    state: State<'_, AppState>,
    project_id: String,
    shot_id: String,
    take_id: String,
) -> AppResult<DirectorProject> {
    store::delete_take(&state.paths, &project_id, &shot_id, &take_id)
}

#[tauri::command]
pub async fn capture_video_frame(
    state: State<'_, AppState>,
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

#[tauri::command]
pub async fn extract_video_audio(
    state: State<'_, AppState>,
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

#[tauri::command]
pub async fn detect_video_scenes(
    state: State<'_, AppState>,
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

#[tauri::command]
pub async fn export_project_movie(
    state: State<'_, AppState>,
    project_id: String,
    out_path: Option<String>,
    scale_mode: Option<String>,
    mute_audio: Option<bool>,
) -> AppResult<String> {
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

    let target = match out_path.filter(|s| !s.trim().is_empty()) {
        Some(p) => PathBuf::from(p),
        None => {
            let safe_title: String = project
                .title
                .chars()
                .map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                .take(30)
                .collect();
            let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
            state.paths.outputs_dir.join(format!(
                "{}_{}.mp4",
                if safe_title.is_empty() { "movie" } else { &safe_title },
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
    Ok(target.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn export_project_pack(
    state: State<'_, AppState>,
    project_id: String,
    out_zip_path: String,
) -> AppResult<String> {
    let dest = PathBuf::from(&out_zip_path);
    store::export_project_pack(&state.paths, &project_id, &dest)?;
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn import_project_pack(
    state: State<'_, AppState>,
    zip_path: String,
) -> AppResult<DirectorProject> {
    store::import_project_pack(&state.paths, &PathBuf::from(zip_path))
}

#[tauri::command]
pub async fn run_director_shot(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    shot_id: String,
) -> AppResult<DirectorProject> {
    let cfg = state.config.read().await.clone();
    state.render_ctrl.begin_run().await;
    client::render_director_shot(
        &app,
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

#[tauri::command]
pub async fn run_director_batch(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    shot_ids: Vec<String>,
) -> AppResult<DirectorProject> {
    let cfg = state.config.read().await.clone();
    state.render_ctrl.begin_run().await;
    let mut latest = store::get_project(&state.paths, &project_id)?;
    for sid in shot_ids {
        if state.render_ctrl.is_cancelled() {
            break;
        }
        latest = client::render_director_shot(
            &app,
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

#[tauri::command]
pub async fn cancel_render_jobs(state: State<'_, AppState>) -> AppResult<()> {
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

#[tauri::command]
pub async fn upscale_shot_take(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    shot_id: String,
    take_id: String,
    upscaler: String,
) -> AppResult<DirectorProject> {
    let cfg = state.config.read().await.clone();
    state.render_ctrl.begin_run().await;
    client::upscale_shot_take(
        &app,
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

#[tauri::command]
pub async fn generate_workshop_image(
    state: State<'_, AppState>,
    request: WorkshopImageRequest,
) -> AppResult<WorkshopImageResponse> {
    let cfg = state.config.read().await.clone();
    client::generate_workshop_image(
        &state.paths,
        &state.media_server,
        &state.supervisor,
        &cfg,
        request,
    )
    .await
}

#[tauri::command]
pub async fn create_refmod(
    state: State<'_, AppState>,
    name: String,
    ref_rel_paths: Vec<String>,
    description: Option<String>,
) -> AppResult<String> {
    let cfg = state.config.read().await.clone();
    client::create_refmod(&state.paths, &cfg, &name, &ref_rel_paths, description.as_deref()).await
}

#[tauri::command]
pub async fn list_refmods(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let cfg = state.config.read().await.clone();
    state.supervisor.list_refmods(&cfg).await
}

#[tauri::command]
pub async fn list_model_packs(state: State<'_, AppState>) -> AppResult<Vec<ModelPackInfo>> {
    let cfg = state.config.read().await.clone();
    let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
    let rec_id = doc
        .as_ref()
        .map(|d| d.recommendation.recommended_pack_id.as_str())
        .unwrap_or("video_core_int4");
    Ok(build_model_packs(&state.paths, &cfg, rec_id))
}

#[tauri::command]
pub async fn download_model_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
) -> AppResult<()> {
    let cfg = state.config.read().await.clone();
    let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
    let rec_id = doc
        .as_ref()
        .map(|d| d.recommendation.recommended_pack_id.as_str())
        .unwrap_or("video_core_int4");
    state
        .downloader
        .download_pack(&app, &state.paths, &cfg, &pack_id, rec_id)
        .await
}

#[tauri::command]
pub async fn cancel_model_download(state: State<'_, AppState>, pack_id: String) -> AppResult<()> {
    state.downloader.cancel(&pack_id).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_model_file(state: State<'_, AppState>, dest_rel: String) -> AppResult<()> {
    delete_local_model_file(&state.paths, &dest_rel)
}

#[tauri::command]
pub async fn get_models_storage_summary(
    state: State<'_, AppState>,
) -> AppResult<ModelsStorageSummary> {
    let cfg = state.config.read().await.clone();
    Ok(compute_models_storage(&state.paths, &cfg))
}

#[tauri::command]
pub async fn read_license_notices(state: State<'_, AppState>) -> AppResult<LicenseBundle> {
    let tela_lic = std::fs::read_to_string(state.paths.tela_runtime_dir.join("LICENSE"))
        .unwrap_or_else(|_| "Sfumato AI — Tela (Business Source License 1.1)".to_string());
    let notices =
        std::fs::read_to_string(state.paths.tela_runtime_dir.join("THIRD_PARTY_NOTICES.txt"))
            .unwrap_or_else(|_| "包含 NVIDIA CUDA Runtime、FFmpeg (LGPL-2.1)、Qwen2 Tokenizer (Apache-2.0)。".to_string());
    Ok(LicenseBundle {
        tela_license: tela_lic,
        third_party_notices: notices,
    })
}

/// 原生打开任意盘符目录或文件（绕过 Tauri opener 插件 scope 对非系统盘路径的限制）
#[tauri::command]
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

#[tauri::command]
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

#[tauri::command]
pub async fn reveal_project_file(state: State<'_, AppState>, rel_path: String) -> AppResult<()> {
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

/// 聚合所有历史生成资产（快速创作历史 + 所有工程的分镜成片、工作坊/截帧/提取音轨资产 + 导出成片），零 base64
#[tauri::command]
pub async fn list_history_assets(
    state: State<'_, AppState>,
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

    // 1. 快速创作历史（视频 / 静帧 / 2x 超清）
    if let Ok(quick_items) = quick_lab::list_history(&state.paths) {
        for q in quick_items {
            let mtype = if q.kind == "image" { "image" } else { "video" };
            let src_label = match q.kind.as_str() {
                "image" => "快速静帧",
                "upscale" => "2x 超清",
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

    // 2. 各导演台工程内的分镜成片与共享资产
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
                    img.alias
                        .clone()
                        .if_empty_or(|| img.original_name.clone().unwrap_or_else(|| "项目图片".into())),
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
                    vid.alias
                        .clone()
                        .if_empty_or(|| vid.original_name.clone().unwrap_or_else(|| "项目视频".into())),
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
                    aud.alias
                        .clone()
                        .if_empty_or(|| aud.original_name.clone().unwrap_or_else(|| "项目音频".into())),
                    "剧组音频",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
            // 项目 assets/ 中由 AI 工作坊生成或截帧/提取音轨落盘但尚未入库的文件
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
                        let (mtype, label) = if lower.starts_with("workshop_") && lower.ends_with(".png") {
                            ("image", "工作坊生图")
                        } else if lower.starts_with("frame_") && lower.ends_with(".png") {
                            ("image", "视频截帧")
                        } else if lower.starts_with("audio_") && (lower.ends_with(".wav") || lower.ends_with(".mp3")) {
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

    // 3. 成品导出目录 outputs/*.mp4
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

/// 将任意历史相对路径安全复制导入为当前项目的独立资产（删除锚点隔离，不跨项目互相污染）
#[tauri::command]
pub async fn import_project_media_from_rel(
    state: State<'_, AppState>,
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

#[tauri::command]
pub async fn import_source_clip_from_rel(
    state: State<'_, AppState>,
    project_id: String,
    source_rel_path: String,
) -> AppResult<DirectorSourceClip> {
    let abs_src = state.paths.resolve_safe_rel_path(&source_rel_path)?;
    if !abs_src.is_file() {
        return Err(AppError::msg("目标历史视频不存在"));
    }
    import_source_clip(state, project_id, abs_src.to_string_lossy().to_string()).await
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

#[tauri::command]
pub async fn list_quick_outputs(state: State<'_, AppState>) -> AppResult<Vec<QuickOutputItem>> {
    quick_lab::list_history(&state.paths)
}

#[tauri::command]
pub async fn delete_quick_output(state: State<'_, AppState>, item_id: String) -> AppResult<()> {
    quick_lab::delete_history_item(&state.paths, &item_id)
}

#[tauri::command]
pub async fn quick_run_video(
    app: AppHandle,
    state: State<'_, AppState>,
    request: QuickVideoRequest,
) -> AppResult<QuickOutputItem> {
    let cfg = state.config.read().await.clone();
    state.render_ctrl.begin_run().await;
    quick_lab::run_quick_video(
        &app,
        &state.paths,
        &state.media_server,
        &state.supervisor,
        &state.render_ctrl,
        &cfg,
        request,
    )
    .await
}

#[tauri::command]
pub async fn quick_run_image(
    app: AppHandle,
    state: State<'_, AppState>,
    request: QuickImageRequest,
) -> AppResult<QuickOutputItem> {
    let cfg = state.config.read().await.clone();
    state.render_ctrl.begin_run().await;
    quick_lab::run_quick_image(
        &app,
        &state.paths,
        &state.supervisor,
        &state.render_ctrl,
        &cfg,
        request,
    )
    .await
}

#[tauri::command]
pub async fn quick_upscale_video(
    app: AppHandle,
    state: State<'_, AppState>,
    source_path: String,
    upscaler: String,
) -> AppResult<QuickOutputItem> {
    let cfg = state.config.read().await.clone();
    state.render_ctrl.begin_run().await;
    quick_lab::run_quick_upscale(
        &app,
        &state.paths,
        &state.media_server,
        &state.supervisor,
        &state.render_ctrl,
        &cfg,
        &source_path,
        &upscaler,
    )
    .await
}

#[tauri::command]
pub async fn promote_quick_to_project(
    state: State<'_, AppState>,
    item_id: String,
) -> AppResult<DirectorProject> {
    quick_lab::promote_to_project(&state.paths, &item_id)
}
