//! RefMod 角色固定卡制作、封面缩略图管理与本地安全清理

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::media::ffmpeg;
use crate::paths::{AppConfig, AppPaths};
use crate::process::silent_tokio_cmd;
use crate::project::store::now_ms;
use crate::tela::controller::RenderController;
use crate::tela::doctor::scan_model_inventory;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefModInfo {
    pub name: String,
    #[serde(default)]
    pub thumb_rel_path: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub ref_count: Option<usize>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub is_external: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefModSidecarMeta {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    ref_count: Option<usize>,
    #[serde(default)]
    created_at: Option<i64>,
}

fn sanitize_refmod_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim().trim_end_matches(".safetensors");
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(AppError::msg("角色卡名称非法"));
    }
    Ok(trimmed.to_string())
}

fn find_local_refmod_thumb_rel(paths: &AppPaths, safe_name: &str) -> Option<String> {
    let dir = paths.models_dir.join("refmods");
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let p = dir.join(format!("{safe_name}.thumb.{ext}"));
        if p.is_file() {
            if let Some(rel) = paths.to_rel_path(&p) {
                return Some(rel);
            }
        }
    }
    None
}

async fn write_refmod_thumb_from_file(
    paths: &AppPaths,
    safe_name: &str,
    src_abs: &Path,
) -> Option<String> {
    let dir = paths.models_dir.join("refmods");
    let _ = fs::create_dir_all(&dir);
    // 清理旧的异扩展名缩略图，避免多份残留
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let old = dir.join(format!("{safe_name}.thumb.{ext}"));
        if old.is_file() {
            let _ = fs::remove_file(old);
        }
    }
    let out_jpg = dir.join(format!("{safe_name}.thumb.jpg"));
    if ffmpeg::generate_image_thumbnail(paths, src_abs, &out_jpg)
        .await
        .is_ok()
        && out_jpg.is_file()
    {
        return paths.to_rel_path(&out_jpg);
    }
    // FFmpeg 不可用时兜底直接拷贝原图作为缩略图文件（绝不存 base64）
    let ext = src_abs
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png" | "webp"))
        .unwrap_or_else(|| "jpg".to_string());
    let fallback = dir.join(format!("{safe_name}.thumb.{ext}"));
    if fs::copy(src_abs, &fallback).is_ok() {
        return paths.to_rel_path(&fallback);
    }
    None
}

/// 列出全部已安装 RefMod 角色固定卡（附带磁盘缩略图相对路径与元信息）
pub fn list_refmod_infos(paths: &AppPaths, cfg: &AppConfig) -> Vec<RefModInfo> {
    let inv = scan_model_inventory(paths, cfg);
    let local_dir = paths.models_dir.join("refmods");
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for raw in inv.refmods {
        let name = raw.trim_end_matches(".safetensors").to_string();
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let local_st = local_dir.join(format!("{name}.safetensors"));
        let is_external = !local_st.is_file();
        let thumb_rel_path = find_local_refmod_thumb_rel(paths, &name);

        let meta_path = local_dir.join(format!("{name}.meta.json"));
        let meta = fs::read_to_string(&meta_path)
            .ok()
            .and_then(|s| serde_json::from_str::<RefModSidecarMeta>(&s).ok())
            .unwrap_or_default();

        let fallback_mtime = local_st
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);

        out.push(RefModInfo {
            name,
            thumb_rel_path,
            description: meta.description,
            ref_count: meta.ref_count,
            created_at: meta.created_at.or(fallback_mtime),
            is_external,
        });
    }
    out
}

/// 为已存在的角色固定卡设置/更新封面缩略图（落盘到 models/refmods/<name>.thumb.jpg）
pub async fn set_refmod_thumb(
    paths: &AppPaths,
    cfg: &AppConfig,
    name: &str,
    source_rel_path: &str,
) -> AppResult<RefModInfo> {
    let safe_name = sanitize_refmod_name(name)?;
    let src_abs = paths.resolve_safe_rel_path(source_rel_path)?;
    if !src_abs.is_file() {
        return Err(AppError::msg(format!("封面参考图不存在: {source_rel_path}")));
    }
    let thumb_rel = write_refmod_thumb_from_file(paths, &safe_name, &src_abs)
        .await
        .ok_or_else(|| AppError::msg("生成角色卡封面缩略图失败"))?;

    let mut info = list_refmod_infos(paths, cfg)
        .into_iter()
        .find(|i| i.name == safe_name)
        .unwrap_or(RefModInfo {
            name: safe_name,
            thumb_rel_path: None,
            description: None,
            ref_count: None,
            created_at: None,
            is_external: false,
        });
    info.thumb_rel_path = Some(thumb_rel);
    Ok(info)
}

/// 一键制作 RefMod 角色固定卡（落盘到 TELA_MODELS/refmods/<name>.safetensors + <name>.thumb.jpg + <name>.meta.json）
pub async fn create_refmod(
    paths: &AppPaths,
    controller: &RenderController,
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

    let mut abs_refs: Vec<PathBuf> = Vec::with_capacity(ref_rel_paths.len());
    for rel in ref_rel_paths {
        let abs = paths.resolve_safe_rel_path(rel)?;
        if !abs.exists() {
            return Err(AppError::msg(format!("参考图不存在: {rel}")));
        }
        abs_refs.push(abs);
    }

    let _gpu_guard = controller
        .acquire_gpu(format!("制作角色卡 · {safe_name}"))
        .await;
    let tela_bin = paths.effective_tela_bin(cfg);
    let mut cmd = silent_tokio_cmd(&tela_bin);
    cmd.arg("refmod");
    for abs in &abs_refs {
        cmd.arg("--ref").arg(abs);
    }
    cmd.arg("-o").arg(&safe_name);
    cmd.arg("--name").arg(name.trim());
    let clean_desc = description
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(desc) = &clean_desc {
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

    // 自动用首张参考图生成封面缩略图并落盘元信息（零 base64）
    if let Some(first_ref) = abs_refs.first() {
        let _ = write_refmod_thumb_from_file(paths, &safe_name, first_ref).await;
    }
    let meta = RefModSidecarMeta {
        description: clean_desc,
        ref_count: Some(abs_refs.len()),
        created_at: Some(now_ms()),
    };
    let meta_path = paths
        .models_dir
        .join("refmods")
        .join(format!("{safe_name}.meta.json"));
    if let Ok(json_str) = serde_json::to_string_pretty(&meta) {
        let _ = fs::write(meta_path, json_str);
    }

    Ok(safe_name)
}

/// 删除本地 RefMod 角色固定卡及配套缩略图/元信息（仅删除本地 models/refmods/，不动外部共享目录）
pub fn delete_refmod(paths: &AppPaths, name: &str) -> AppResult<()> {
    let trimmed = sanitize_refmod_name(name)?;
    let dir = paths.models_dir.join("refmods");
    let target = dir.join(format!("{trimmed}.safetensors"));
    if !target.is_file() {
        return Err(AppError::msg(format!(
            "本地未找到角色卡「{trimmed}」（可能位于外部只读模型目录或已删除）"
        )));
    }
    fs::remove_file(&target)?;
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let thumb = dir.join(format!("{trimmed}.thumb.{ext}"));
        if thumb.is_file() {
            let _ = fs::remove_file(thumb);
        }
    }
    let meta = dir.join(format!("{trimmed}.meta.json"));
    if meta.is_file() {
        let _ = fs::remove_file(meta);
    }
    Ok(())
}
