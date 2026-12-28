//! RefMod 角色固定卡制作与本地安全清理

use std::path::PathBuf;

use crate::error::{AppError, AppResult};
use crate::paths::{AppConfig, AppPaths};
use crate::process::silent_tokio_cmd;
use crate::tela::controller::RenderController;

/// 一键制作 RefMod 角色固定卡（落盘到 TELA_MODELS/refmods/<name>.safetensors）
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
    for abs in abs_refs {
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

/// 删除本地 RefMod 角色固定卡（仅删除本地 models/refmods/<name>.safetensors，不动外部共享目录）
pub fn delete_refmod(paths: &AppPaths, name: &str) -> AppResult<()> {
    let trimmed = name.trim().trim_end_matches(".safetensors");
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(AppError::msg("角色卡名称非法"));
    }
    let target = paths
        .models_dir
        .join("refmods")
        .join(format!("{trimmed}.safetensors"));
    if !target.is_file() {
        return Err(AppError::msg(format!(
            "本地未找到角色卡「{trimmed}」（可能位于外部只读模型目录或已删除）"
        )));
    }
    std::fs::remove_file(&target)?;
    Ok(())
}
