//! 快速创作历史持久化、输入素材哈希去重暂存与一键转入导演台项目

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::paths::AppPaths;
use crate::project::store;
use crate::project::types::{DirectorAsset, DirectorMediaRef, DirectorProject, DirectorShotTake};
use crate::quick_lab::QuickOutputItem;
use crate::tela::compiler::MAX_SHOT_DURATION_SEC;

pub(super) fn quick_dir(paths: &AppPaths) -> PathBuf {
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

pub(super) fn push_history_item(
    paths: &AppPaths,
    item: QuickOutputItem,
) -> AppResult<QuickOutputItem> {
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

pub(super) fn resolve_input_path(paths: &AppPaths, path_or_rel: &str) -> AppResult<PathBuf> {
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

/// 将外部选择的参考图片/视频/音频落盘至 `outputs/quick/inputs/` 并按内容哈希流式去重，返回安全相对路径（零 base64）
pub fn stage_quick_input(paths: &AppPaths, source_path: &str) -> AppResult<String> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::msg("未指定输入文件路径"));
    }
    if !trimmed.contains(':') && !trimmed.starts_with('/') {
        if let Ok(existing) = paths.resolve_safe_rel_path(trimmed) {
            if existing.is_file() {
                return Ok(trimmed.replace('\\', "/"));
            }
        }
    }
    let src_abs = resolve_input_path(paths, trimmed)?;
    let mut reader = fs::File::open(&src_abs)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    drop(reader);
    let hash_hex = hex::encode(hasher.finalize());
    let short_hash = &hash_hex[..16];

    let ext = src_abs
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| {
            matches!(
                s.as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "bmp"
                    | "mp4"
                    | "mov"
                    | "mkv"
                    | "webm"
                    | "avi"
                    | "wav"
                    | "mp3"
                    | "flac"
                    | "aac"
                    | "m4a"
                    | "ogg"
            )
        })
        .unwrap_or_else(|| "png".to_string());

    let inputs_dir = quick_dir(paths).join("inputs");
    fs::create_dir_all(&inputs_dir)?;
    let dst = inputs_dir.join(format!("in_{short_hash}.{ext}"));
    if !dst.is_file() {
        fs::copy(&src_abs, &dst)?;
    }
    paths.cleanup_uploaded_temp_file(&src_abs);
    paths
        .to_rel_path(&dst)
        .ok_or_else(|| AppError::msg("计算暂存参考素材相对路径失败"))
}

pub(super) fn is_image_file_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp"
            )
        })
        .unwrap_or(false)
}

fn is_image_rel_path(rel: &str) -> bool {
    is_image_file_path(Path::new(rel.trim()))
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

    if item.kind == "image" || is_image_rel_path(&item.rel_path) {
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
            paths.resolve_safe_rel_path(tr).ok().and_then(|abs| {
                store::import_file_into_project(paths, &proj.id, &abs, "thumbs")
                    .ok()
                    .map(|(r, _)| r)
            })
        });
        let take_id = format!("take_{}", &Uuid::new_v4().simple().to_string()[..10]);
        if let Some(shot) = proj.shots.first_mut() {
            shot.prompt = item.prompt.clone();
            shot.duration_sec = item
                .duration_sec
                .unwrap_or(5.0)
                .clamp(1.0, MAX_SHOT_DURATION_SEC);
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
                source_rel_path: item.source_rel_path.clone(),
                source_take_id: None,
                compare_kind: if item.kind == "upscale" {
                    Some("upscale".into())
                } else if item.source_rel_path.is_some() {
                    Some("repaint".into())
                } else {
                    None
                },
            });
            shot.active_take_id = Some(take_id);
        }
        proj.shots.push(store::make_default_shot(2, "r2v", ""));
    }

    store::save_project(paths, proj)
}
