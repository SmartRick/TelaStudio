//! 本地及 ComfyUI 共享模型查找、安全删除与磁盘占用统计

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::paths::{AppConfig, AppPaths};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsStorageSummary {
    pub local_bytes: u64,
    pub local_file_count: usize,
    pub external_linked: bool,
}

/// 跟随符号链接验证目标为有效非空文件（兼容云平台只读去重软链，同时拒绝损坏软链与 0 字节残片）
pub(crate) fn is_valid_model_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// 在指定目录下按最大深度 `max_depth` 查找与 `target_name` 匹配（大小写不敏感）的有效模型文件
fn find_file_in_dir_recursive(dir: &Path, target_name: &OsStr, depth: usize, max_depth: usize) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let direct = dir.join(target_name);
    if is_valid_model_file(&direct) {
        return Some(direct);
    }
    if depth >= max_depth {
        return None;
    }
    let target_low = target_name.to_string_lossy().to_ascii_lowercase();
    let rd = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            subdirs.push(p);
        } else if meta.is_file() && meta.len() > 0 {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                if name.to_ascii_lowercase() == target_low {
                    return Some(p);
                }
            }
        }
    }
    for sub in subdirs {
        if let Some(hit) = find_file_in_dir_recursive(&sub, target_name, depth + 1, max_depth) {
            return Some(hit);
        }
    }
    None
}

const KNOWN_MODEL_SUBDIRS: &[&str] = &[
    "diffusion_models",
    "unet",
    "text_encoders",
    "clip",
    "vae",
    "vae_approx",
    "loras",
    "upscale_models",
    "latent_upscale_models",
    "model_patches",
    "SEEDVR2",
];

pub(crate) fn find_installed_file(paths: &AppPaths, cfg: &AppConfig, dest_rel: &str) -> Option<(String, bool)> {
    let primary = paths.models_dir.join(dest_rel);
    if is_valid_model_file(&primary) {
        return Some((primary.to_string_lossy().to_string(), false));
    }
    if let Some(fname) = Path::new(dest_rel).file_name() {
        if let Some(parent_rel) = Path::new(dest_rel).parent().filter(|p| !p.as_os_str().is_empty()) {
            let local_parent = paths.models_dir.join(parent_rel);
            if let Some(hit) = find_file_in_dir_recursive(&local_parent, fname, 0, 2) {
                return Some((hit.to_string_lossy().to_string(), false));
            }
        }
    }

    if let Some(cm) = cfg
        .comfyui_models_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let root = PathBuf::from(cm);
        let direct = root.join(dest_rel);
        if is_valid_model_file(&direct) {
            return Some((direct.to_string_lossy().to_string(), true));
        }
        // 检查同文件名落在 ComfyUI 常见同义子目录及其 2 层子目录内（与 doctor::inventory::walk_safetensors 保持一致）
        if let Some(fname) = Path::new(dest_rel).file_name() {
            for alt_sub in KNOWN_MODEL_SUBDIRS {
                let sub_dir = root.join(alt_sub);
                if let Some(hit) = find_file_in_dir_recursive(&sub_dir, fname, 0, 2) {
                    return Some((hit.to_string_lossy().to_string(), true));
                }
            }
        }
    }
    None
}

/// 安全删除便携 models/ 目录内的单个权重文件或损坏软链（绝不误删外部 ComfyUI 目录文件）
pub fn delete_local_model_file(paths: &AppPaths, dest_rel: &str) -> AppResult<()> {
    let cleaned = dest_rel.trim().replace('\\', "/");
    if cleaned.is_empty() || cleaned.starts_with('/') || cleaned.contains("..") || cleaned.contains(':') {
        return Err(AppError::msg("非法的模型相对路径"));
    }
    let target = paths.models_dir.join(&cleaned);
    let sym_meta = std::fs::symlink_metadata(&target).map_err(|_| {
        AppError::msg("本地模型目录中未找到该文件（外部复用目录文件受保护，不会删除）")
    })?;
    if sym_meta.is_dir() {
        return Err(AppError::msg("目标路径为目录，拒绝删除"));
    }
    std::fs::remove_file(&target)
        .map_err(|e| AppError::msg(format!("删除模型文件失败：{e}")))?;
    // 同时清理可能残留的断点续传分片
    let part = target.with_extension("safetensors.part");
    if std::fs::symlink_metadata(&part).map(|m| !m.is_dir()).unwrap_or(false) {
        let _ = std::fs::remove_file(part);
    }
    Ok(())
}

/// 统计便携 models/ 目录下的已下载权重总占用（跟随符号链接以兼容云端去重链接）
pub fn compute_models_storage(paths: &AppPaths, cfg: &AppConfig) -> ModelsStorageSummary {
    fn walk_dir(dir: &Path, depth: usize, bytes: &mut u64, count: &mut usize) {
        if depth > 3 {
            return;
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                // 使用 std::fs::metadata 跟随符号链接（云平台常将大模型文件软链至只读去重池）
                let Ok(meta) = std::fs::metadata(&p) else {
                    continue;
                };
                if meta.is_dir() {
                    walk_dir(&p, depth + 1, bytes, count);
                } else if meta.is_file() {
                    if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                        let low = ext.to_ascii_lowercase();
                        if low == "safetensors" || low == "part" || low == "gguf" || low == "pt" {
                            *bytes += meta.len();
                            if low == "safetensors" {
                                *count += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut local_bytes = 0u64;
    let mut local_file_count = 0usize;
    walk_dir(&paths.models_dir, 0, &mut local_bytes, &mut local_file_count);
    let external_linked = cfg
        .comfyui_models_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && Path::new(s).exists())
        .is_some();

    ModelsStorageSummary {
        local_bytes,
        local_file_count,
        external_linked,
    }
}

