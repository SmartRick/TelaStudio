use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{AppError, AppResult};
use crate::paths::AppPaths;
use crate::project::types::{
    DirectorAudioTrack, DirectorCanvasConfig, DirectorPipelineConfig, DirectorProject,
    DirectorProjectSummary, DirectorSharedAssets, DirectorShot, DirectorShotTake,
    DirectorSourceTimeline,
};

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn validate_project_id(id: &str) -> AppResult<()> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AppError::msg("无效的项目 ID"));
    }
    Ok(())
}

pub fn project_dir(paths: &AppPaths, project_id: &str) -> AppResult<PathBuf> {
    validate_project_id(project_id)?;
    Ok(paths.projects_dir.join(project_id))
}

pub fn project_json_path(paths: &AppPaths, project_id: &str) -> AppResult<PathBuf> {
    Ok(project_dir(paths, project_id)?.join("project.json"))
}

pub fn make_default_shot(index: usize, mode: &str, prompt: &str) -> DirectorShot {
    DirectorShot {
        id: format!("shot_{}", &Uuid::new_v4().simple().to_string()[..10]),
        title: format!("分镜 {:02}", index),
        mode: mode.to_string(),
        prompt: prompt.to_string(),
        duration_sec: 5.0,
        start_frame: None,
        end_frame: None,
        refs: Vec::new(),
        ref_videos: Vec::new(),
        ref_audios: Vec::new(),
        source_start_sec: None,
        source_end_sec: None,
        remake_enabled: false,
        remake_mode: "swap".to_string(),
        remake_pins: Vec::new(),
        control_rel_path: None,
        control_strength: 0.85,
        control_start: 0.0,
        control_end: 1.0,
        continuity_from_prev: index > 1,
        continuity_overlap: 21,
        continuity_redraw: 0.1,
        dub_mode: false,
        mask_rel_path: None,
        mask_feather: 12,
        mask_grow: 0,
        mask_denoise: 0.85,
        facefix: false,
        refmod_id: None,
        refmod_strength: 1.0,
        audio_override: false,
        audio_mode: "generate".to_string(),
        ref_image_size: "match".to_string(),
        loras: Vec::new(),
        selected_for_run: true,
        takes: Vec::new(),
        active_take_id: None,
    }
}

pub fn build_default_project(
    title: Option<String>,
    template: Option<&str>,
    aspect_ratio_override: Option<&str>,
) -> DirectorProject {
    let ts = now_ms();
    let id = format!("proj_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let tpl = template.unwrap_or("comic_r2v");

    let (default_aspect, shots) = match tpl {
        "cinema_fl2v" => (
            "16:9".to_string(),
            vec![
                make_default_shot(1, "fl2v", ""),
                make_default_shot(2, "fl2v", ""),
            ],
        ),
        "vertical_short" => (
            "9:16".to_string(),
            vec![
                make_default_shot(1, "r2v", ""),
                make_default_shot(2, "r2v", ""),
            ],
        ),
        "blank" => ("16:9".to_string(), vec![make_default_shot(1, "t2v", "")]),
        _ => (
            "16:9".to_string(),
            vec![
                make_default_shot(1, "r2v", ""),
                make_default_shot(2, "r2v", ""),
            ],
        ),
    };
    let aspect_ratio = aspect_ratio_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_aspect);

    DirectorProject {
        id,
        schema_version: 2,
        title: title
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未命名影片".to_string()),
        description: String::new(),
        created_at: ts,
        updated_at: ts,
        canvas: DirectorCanvasConfig {
            aspect_ratio,
            megapixels: 0.45,
            custom_width: 864,
            custom_height: 480,
            fps: 24,
            audio_mode: "generate".to_string(),
        },
        pipeline: DirectorPipelineConfig {
            preset: "turbo_draft".to_string(),
            steps: 6,
            cfg: 1.0,
            negative_prompt: String::new(),
            sampler: "lcm".to_string(),
            seed: -1,
            auto_random_seed: true,
            use_turbo_lora: true,
            turbo_strength: 1.0,
            turbo_engine: "auto".to_string(),
            spectral_mode: "off".to_string(),
            step_cache: "off".to_string(),
            upscaler: "none".to_string(),
            latent_upscaler: "none".to_string(),
            codec_opsd: false,
            window_frames: 0,
            window_overlap: 0,
            fl2va_model: None,
            ref2va_model: None,
            fl2va_turbo_lora: None,
            ref2va_turbo_lora: None,
        },
        source_timeline: DirectorSourceTimeline::default(),
        shared: DirectorSharedAssets {
            common_enabled: true,
            common_prompt: String::new(),
            images: Vec::new(),
            videos: Vec::new(),
            audios: Vec::new(),
        },
        run_select_enabled: false,
        shots,
        video_track_muted: false,
        video_track_volume: 1.0,
        audio_tracks: vec![DirectorAudioTrack {
            id: format!("atrk_{}", &Uuid::new_v4().simple().to_string()[..8]),
            name: "音效 / 配乐".to_string(),
            role: "sfx".to_string(),
            volume: 1.0,
            muted: false,
            solo: false,
            locked: false,
            clips: Vec::new(),
        }],
    }
}

pub fn summarize_project(p: &DirectorProject) -> DirectorProjectSummary {
    let mut rendered = 0usize;
    let mut total_dur = 0.0f64;
    let mut cover: Option<String> = None;

    for s in &p.shots {
        total_dur += s.duration_sec.max(0.5);
        let active_take = s
            .active_take_id
            .as_deref()
            .and_then(|aid| s.takes.iter().find(|t| t.id == aid))
            .or_else(|| s.takes.first());
        if let Some(take) = active_take {
            rendered += 1;
            if cover.is_none() {
                cover = take.thumb_rel_path.clone();
            }
        }
        if cover.is_none() {
            if let Some(sf) = &s.start_frame {
                cover = Some(sf.rel_path.clone());
            } else if let Some(r) = s.refs.first() {
                cover = Some(r.rel_path.clone());
            }
        }
    }
    if cover.is_none() {
        cover = p.shared.images.first().map(|i| i.rel_path.clone());
    }

    DirectorProjectSummary {
        id: p.id.clone(),
        title: p.title.clone(),
        description: p.description.clone(),
        aspect_ratio: p.canvas.aspect_ratio.clone(),
        shot_count: p.shots.len(),
        rendered_shot_count: rendered,
        total_duration_sec: (total_dur * 100.0).round() / 100.0,
        updated_at: p.updated_at,
        created_at: p.created_at,
        cover_rel_path: cover,
    }
}

pub fn list_projects(paths: &AppPaths) -> AppResult<Vec<DirectorProjectSummary>> {
    fs::create_dir_all(&paths.projects_dir)?;
    let mut items = Vec::new();
    for entry in fs::read_dir(&paths.projects_dir)? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let p_json = entry.path().join("project.json");
        if !p_json.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&p_json) {
            if let Ok(proj) = serde_json::from_str::<DirectorProject>(&raw) {
                items.push(summarize_project(&proj));
            }
        }
    }
    items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(items)
}

pub fn get_project(paths: &AppPaths, project_id: &str) -> AppResult<DirectorProject> {
    let p_json = project_json_path(paths, project_id)?;
    if !p_json.is_file() {
        return Err(AppError::msg(format!("项目不存在: {project_id}")));
    }
    let raw = fs::read_to_string(&p_json)?;
    let proj: DirectorProject = serde_json::from_str(&raw)?;
    Ok(proj)
}

pub fn save_project(paths: &AppPaths, mut project: DirectorProject) -> AppResult<DirectorProject> {
    validate_project_id(&project.id)?;
    let dir = project_dir(paths, &project.id)?;
    for sub in ["assets", "takes", "thumbs", "masks", "exports"] {
        fs::create_dir_all(dir.join(sub))?;
    }
    project.updated_at = now_ms();
    let p_json = dir.join("project.json");
    let tmp = dir.join("project.json.tmp");
    let serialized = serde_json::to_string_pretty(&project)?;
    fs::write(&tmp, serialized)?;
    fs::rename(&tmp, &p_json)?;
    Ok(project)
}

pub fn create_project(
    paths: &AppPaths,
    title: Option<String>,
    template: Option<&str>,
    aspect_ratio: Option<&str>,
) -> AppResult<DirectorProject> {
    let proj = build_default_project(title, template, aspect_ratio);
    save_project(paths, proj)
}

pub fn rename_project(
    paths: &AppPaths,
    project_id: &str,
    title: &str,
) -> AppResult<DirectorProjectSummary> {
    let clean = title.trim();
    if clean.is_empty() {
        return Err(AppError::msg("项目名称不能为空"));
    }
    let mut proj = get_project(paths, project_id)?;
    proj.title = clean.to_string();
    let saved = save_project(paths, proj)?;
    Ok(summarize_project(&saved))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> AppResult<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else if p.is_file() {
            fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

pub fn duplicate_project(paths: &AppPaths, project_id: &str) -> AppResult<DirectorProject> {
    let src_dir = project_dir(paths, project_id)?;
    let src_json = src_dir.join("project.json");
    if !src_json.is_file() {
        return Err(AppError::msg(format!("项目不存在: {project_id}")));
    }

    let new_id = format!("proj_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let dest_dir = project_dir(paths, &new_id)?;
    copy_dir_recursive(&src_dir, &dest_dir)?;

    let raw = fs::read_to_string(dest_dir.join("project.json"))?;
    let old_prefix = format!("projects/{project_id}/");
    let new_prefix = format!("projects/{new_id}/");
    let rewritten = raw.replace(&old_prefix, &new_prefix);
    let mut proj: DirectorProject = serde_json::from_str(&rewritten)?;
    let ts = now_ms();
    proj.id = new_id;
    proj.title = format!("{} 副本", proj.title.trim());
    proj.created_at = ts;
    proj.updated_at = ts;
    save_project(paths, proj)
}

pub fn delete_project(paths: &AppPaths, project_id: &str) -> AppResult<()> {
    let dir = project_dir(paths, project_id)?;
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// 将用户选择的本地文件复制落盘到项目 assets 目录，返回相对路径（绝不存 base64）
pub fn import_file_into_project(
    paths: &AppPaths,
    project_id: &str,
    src_path: &Path,
    subdir: &str,
) -> AppResult<(String, String)> {
    if !src_path.is_file() {
        return Err(AppError::msg("所选文件不存在"));
    }
    let dir = project_dir(paths, project_id)?.join(subdir);
    fs::create_dir_all(&dir)?;

    let orig_name = src_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("asset")
        .to_string();
    let ext = src_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.len() <= 10)
        .unwrap_or_else(|| "bin".to_string());

    let stem_safe: String = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(28)
        .collect();
    let uid = &Uuid::new_v4().simple().to_string()[..8];
    let file_name = format!(
        "{}_{}.{}",
        if stem_safe.is_empty() { "media" } else { &stem_safe },
        uid,
        ext
    );
    let dest = dir.join(&file_name);
    fs::copy(src_path, &dest)?;

    let rel = paths
        .to_rel_path(&dest)
        .ok_or_else(|| AppError::msg("无法计算素材相对路径"))?;
    Ok((rel, orig_name))
}

/// 将前端画布生成的 PNG 原始字节（Vec<u8>，非 base64 持久化）直接写入 masks/
pub fn save_raw_png_into_project(
    paths: &AppPaths,
    project_id: &str,
    subdir: &str,
    prefix: &str,
    png_bytes: &[u8],
) -> AppResult<String> {
    let dir = project_dir(paths, project_id)?.join(subdir);
    fs::create_dir_all(&dir)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let dest = dir.join(format!("{prefix}_{uid}.png"));
    fs::write(&dest, png_bytes)?;
    paths
        .to_rel_path(&dest)
        .ok_or_else(|| AppError::msg("无法计算文件相对路径"))
}

/// 清理单个项目内文件（删除锚点：删除素材/蒙版/Take 时同步删盘）
pub fn remove_project_rel_file(paths: &AppPaths, project_id: &str, rel_path: &str) {
    let prefix = format!("projects/{project_id}/");
    let norm = rel_path.trim().replace('\\', "/");
    if !norm.starts_with(&prefix) {
        return;
    }
    if let Ok(abs) = paths.resolve_safe_rel_path(&norm) {
        if abs.is_file() {
            let _ = fs::remove_file(abs);
        }
    }
}

pub fn register_take(
    paths: &AppPaths,
    project_id: &str,
    shot_id: &str,
    take: DirectorShotTake,
) -> AppResult<DirectorProject> {
    let mut proj = get_project(paths, project_id)?;
    let shot = proj
        .shots
        .iter_mut()
        .find(|s| s.id == shot_id)
        .ok_or_else(|| AppError::msg("找不到目标分镜"))?;
    let tid = take.id.clone();
    shot.takes.insert(0, take);
    shot.active_take_id = Some(tid);
    save_project(paths, proj)
}

pub fn delete_take(
    paths: &AppPaths,
    project_id: &str,
    shot_id: &str,
    take_id: &str,
) -> AppResult<DirectorProject> {
    let mut proj = get_project(paths, project_id)?;
    let shot = proj
        .shots
        .iter_mut()
        .find(|s| s.id == shot_id)
        .ok_or_else(|| AppError::msg("找不到目标分镜"))?;

    if let Some(pos) = shot.takes.iter().position(|t| t.id == take_id) {
        let removed = shot.takes.remove(pos);
        remove_project_rel_file(paths, project_id, &removed.rel_path);
        if let Some(th) = removed.thumb_rel_path {
            remove_project_rel_file(paths, project_id, &th);
        }
        if shot.active_take_id.as_deref() == Some(take_id) {
            shot.active_take_id = shot.takes.first().map(|t| t.id.clone());
        }
    }
    save_project(paths, proj)
}

/// 导出 .mmxpack.zip 工程包（包含 project.json 与项目内所有资产/成片/缩略图）
pub fn export_project_pack(paths: &AppPaths, project_id: &str, out_zip: &Path) -> AppResult<()> {
    let dir = project_dir(paths, project_id)?;
    if !dir.join("project.json").is_file() {
        return Err(AppError::msg("项目不存在"));
    }
    let file = File::create(out_zip)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    fn walk_and_add(
        base: &Path,
        cur: &Path,
        zip: &mut ZipWriter<File>,
        opts: SimpleFileOptions,
    ) -> AppResult<()> {
        for entry in fs::read_dir(cur)? {
            let entry = entry?;
            let p = entry.path();
            let rel = p
                .strip_prefix(base)
                .map_err(|_| AppError::msg("打包路径计算失败"))?
                .to_string_lossy()
                .replace('\\', "/");
            if p.is_dir() {
                walk_and_add(base, &p, zip, opts)?;
            } else if p.is_file() {
                zip.start_file(&rel, opts)?;
                let mut f = File::open(&p)?;
                std::io::copy(&mut f, zip)?;
            }
        }
        Ok(())
    }

    walk_and_add(&dir, &dir, &mut zip, opts)?;
    zip.finish()?;
    Ok(())
}

/// 导入 .mmxpack.zip 工程包，自动分配全新项目 ID 并重写内部相对路径前缀
pub fn import_project_pack(paths: &AppPaths, zip_path: &Path) -> AppResult<DirectorProject> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    let new_id = format!("proj_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let dest_dir = project_dir(paths, &new_id)?;
    fs::create_dir_all(&dest_dir)?;

    let mut raw_project_json = String::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().replace('\\', "/");
        if name.contains("..") || name.starts_with('/') {
            continue;
        }
        if name == "project.json" {
            entry.read_to_string(&mut raw_project_json)?;
            continue;
        }
        let target = dest_dir.join(&name);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&target)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }

    if raw_project_json.is_empty() {
        let _ = fs::remove_dir_all(&dest_dir);
        return Err(AppError::msg("工程包缺少 project.json"));
    }

    let mut proj: DirectorProject = serde_json::from_str(&raw_project_json)?;
    let old_prefix = format!("projects/{}/", proj.id);
    let new_prefix = format!("projects/{new_id}/");
    let rewritten = raw_project_json.replace(&old_prefix, &new_prefix);
    proj = serde_json::from_str(&rewritten)?;
    proj.id = new_id;
    proj.updated_at = now_ms();

    let mut f = File::create(dest_dir.join("project.json"))?;
    f.write_all(serde_json::to_string_pretty(&proj)?.as_bytes())?;
    Ok(proj)
}
