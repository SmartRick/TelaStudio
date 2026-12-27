//! 模型套餐目录与多线程/断点续传下载器（优先 ModelScope 国内高速直链，支持 HF 镜像回退与 SHA256 校验）

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::error::{AppError, AppResult};
use crate::paths::{AppConfig, AppPaths};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFileSpec {
    pub id: String,
    pub label: String,
    pub dest_rel: String,
    pub bytes: u64,
    pub sha256: Option<String>,
    pub modelscope_url: Option<String>,
    pub hf_repo: String,
    pub hf_path: String,
    #[serde(default = "default_rev")]
    pub hf_rev: String,
    pub installed: bool,
    pub installed_location: Option<String>,
    #[serde(default)]
    pub is_external: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsStorageSummary {
    pub local_bytes: u64,
    pub local_file_count: usize,
    pub external_linked: bool,
}

fn default_rev() -> String {
    "main".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackInfo {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub category: String, // "core" | "turbo" | "upscale" | "image"
    pub min_vram_gb: u32,
    pub total_bytes: u64,
    pub installed_bytes: u64,
    pub installed: bool,
    pub recommended: bool,
    pub files: Vec<ModelFileSpec>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub pack_id: String,
    pub file_id: String,
    pub file_label: String,
    pub file_index: usize,
    pub total_files: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub status: String, // "downloading" | "verifying" | "completed" | "cancelled" | "failed"
    pub message: String,
}

pub struct ModelDownloadManager {
    active_cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl ModelDownloadManager {
    pub fn new() -> Self {
        Self {
            active_cancels: Mutex::new(HashMap::new()),
        }
    }

    pub async fn cancel(&self, pack_id: &str) {
        let guard = self.active_cancels.lock().await;
        if let Some(flag) = guard.get(pack_id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub async fn download_pack(
        &self,
        app: &AppHandle,
        paths: &AppPaths,
        cfg: &AppConfig,
        pack_id: &str,
        recommended_pack_id: &str,
    ) -> AppResult<()> {
        let packs = build_model_packs(paths, cfg, recommended_pack_id);
        let pack = packs
            .into_iter()
            .find(|p| p.id == pack_id)
            .ok_or_else(|| AppError::msg("未找到指定的模型方案"))?;

        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut guard = self.active_cancels.lock().await;
            if guard.contains_key(pack_id) {
                return Err(AppError::msg("该模型方案正在下载中"));
            }
            guard.insert(pack_id.to_string(), cancel_flag.clone());
        }

        let res = self
            .run_pack_download(app, paths, cfg, &pack, &cancel_flag)
            .await;

        self.active_cancels.lock().await.remove(pack_id);
        res
    }

    async fn run_pack_download(
        &self,
        app: &AppHandle,
        paths: &AppPaths,
        cfg: &AppConfig,
        pack: &ModelPackInfo,
        cancel_flag: &AtomicBool,
    ) -> AppResult<()> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(45))
            .user_agent("TELA-Studio/0.1")
            .build()?;

        let pending: Vec<&ModelFileSpec> = pack.files.iter().filter(|f| !f.installed).collect();
        let total_files = pending.len();
        if total_files == 0 {
            let _ = app.emit(
                "tela://download-progress",
                DownloadProgressEvent {
                    pack_id: pack.id.clone(),
                    file_id: String::new(),
                    file_label: pack.title.clone(),
                    file_index: 0,
                    total_files: 0,
                    downloaded_bytes: pack.total_bytes,
                    total_bytes: pack.total_bytes,
                    speed_bps: 0,
                    status: "completed".to_string(),
                    message: "模型已全部就绪".to_string(),
                },
            );
            return Ok(());
        }

        for (idx, file_spec) in pending.iter().enumerate() {
            if cancel_flag.load(Ordering::SeqCst) {
                emit_dl(app, &pack.id, file_spec, idx, total_files, 0, file_spec.bytes, 0, "cancelled", "已取消下载");
                return Ok(());
            }

            let target = paths.models_dir.join(&file_spec.dest_rel);
            let part = target.with_extension("safetensors.part");
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).await?;
            }

            let urls = build_candidate_urls(file_spec, &cfg.download_mirror);
            let mut last_err = String::from("所有下载源均失败");
            let mut succeeded = false;

            'url_loop: for url in &urls {
                for attempt in 0..4 {
                    if cancel_flag.load(Ordering::SeqCst) {
                        emit_dl(app, &pack.id, file_spec, idx, total_files, 0, file_spec.bytes, 0, "cancelled", "已取消下载");
                        return Ok(());
                    }
                    match download_with_resume(
                        &client,
                        url,
                        &part,
                        file_spec,
                        &pack.id,
                        idx,
                        total_files,
                        app,
                        cancel_flag,
                    )
                    .await
                    {
                        Ok(true) => {
                            succeeded = true;
                            break 'url_loop;
                        }
                        Ok(false) => {
                            emit_dl(app, &pack.id, file_spec, idx, total_files, 0, file_spec.bytes, 0, "cancelled", "已取消下载");
                            return Ok(());
                        }
                        Err(e) => {
                            last_err = format!("下载重试 ({}/4): {e}", attempt + 1);
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    }
                }
            }

            if !succeeded {
                emit_dl(app, &pack.id, file_spec, idx, total_files, 0, file_spec.bytes, 0, "failed", &last_err);
                return Err(AppError::msg(format!("下载 {} 失败：{}", file_spec.label, last_err)));
            }

            // SHA256 完整性校验
            if let Some(expected) = &file_spec.sha256 {
                emit_dl(app, &pack.id, file_spec, idx, total_files, file_spec.bytes, file_spec.bytes, 0, "verifying", "正在校验文件完整性 (SHA256)...");
                let actual = compute_sha256(&part).await?;
                if !actual.eq_ignore_ascii_case(expected) {
                    let _ = fs::remove_file(&part).await;
                    let msg = format!("{} 文件校验不一致，已自动清理损坏分片，请重试", file_spec.label);
                    emit_dl(app, &pack.id, file_spec, idx, total_files, 0, file_spec.bytes, 0, "failed", &msg);
                    return Err(AppError::msg(msg));
                }
            }

            if target.exists() {
                let _ = fs::remove_file(&target).await;
            }
            fs::rename(&part, &target).await?;
        }

        let _ = app.emit(
            "tela://download-progress",
            DownloadProgressEvent {
                pack_id: pack.id.clone(),
                file_id: String::new(),
                file_label: pack.title.clone(),
                file_index: total_files,
                total_files,
                downloaded_bytes: pack.total_bytes,
                total_bytes: pack.total_bytes,
                speed_bps: 0,
                status: "completed".to_string(),
                message: "模型方案安装完成".to_string(),
            },
        );

        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_with_resume(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    file_spec: &ModelFileSpec,
    pack_id: &str,
    idx: usize,
    total_files: usize,
    app: &AppHandle,
    cancel_flag: &AtomicBool,
) -> AppResult<bool> {
    let mut existing_len = fs::metadata(part_path).await.map(|m| m.len()).unwrap_or(0);
    if file_spec.bytes > 0 && existing_len > file_spec.bytes {
        let _ = fs::remove_file(part_path).await;
        existing_len = 0;
    }
    if file_spec.bytes > 0 && existing_len == file_spec.bytes {
        return Ok(true);
    }

    let mut req = client.get(url);
    if existing_len > 0 {
        req = req.header("Range", format!("bytes={existing_len}-"));
    }

    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() && status.as_u16() != 206 {
        return Err(AppError::msg(format!("HTTP {}", status.as_u16())));
    }

    // 某些镜像忽略 Range 并返回 200 全量，必须清空重下避免文件拼接损坏
    let (mut file, mut downloaded) = if status.as_u16() == 206 && existing_len > 0 {
        let f = OpenOptions::new().append(true).open(part_path).await?;
        (f, existing_len)
    } else {
        let f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part_path)
            .await?;
        (f, 0u64)
    };

    let expected_total = if file_spec.bytes > 0 {
        file_spec.bytes
    } else {
        resp.content_length().map(|l| l + downloaded).unwrap_or(0)
    };

    let mut stream = resp.bytes_stream();
    let mut last_tick = Instant::now();
    let mut bytes_since_tick = 0u64;

    while let Some(chunk) = stream.next().await {
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = file.flush().await;
            return Ok(false);
        }
        let data = chunk?;
        file.write_all(&data).await?;
        downloaded += data.len() as u64;
        bytes_since_tick += data.len() as u64;

        let elapsed = last_tick.elapsed();
        if elapsed >= Duration::from_millis(400) {
            let speed = (bytes_since_tick as f64 / elapsed.as_secs_f64()) as u64;
            emit_dl(
                app,
                pack_id,
                file_spec,
                idx,
                total_files,
                downloaded,
                expected_total,
                speed,
                "downloading",
                &format!("正在下载 {}", file_spec.label),
            );
            last_tick = Instant::now();
            bytes_since_tick = 0;
        }
    }

    file.flush().await?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn emit_dl(
    app: &AppHandle,
    pack_id: &str,
    spec: &ModelFileSpec,
    idx: usize,
    total_files: usize,
    downloaded: u64,
    total: u64,
    speed: u64,
    status: &str,
    msg: &str,
) {
    let _ = app.emit(
        "tela://download-progress",
        DownloadProgressEvent {
            pack_id: pack_id.to_string(),
            file_id: spec.id.clone(),
            file_label: spec.label.clone(),
            file_index: idx + 1,
            total_files,
            downloaded_bytes: downloaded,
            total_bytes: total,
            speed_bps: speed,
            status: status.to_string(),
            message: msg.to_string(),
        },
    );
}

async fn compute_sha256(path: &Path) -> AppResult<String> {
    let mut f = fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn build_candidate_urls(spec: &ModelFileSpec, mirror: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let hf_mirror = format!(
        "https://hf-mirror.com/{}/resolve/{}/{}",
        spec.hf_repo, spec.hf_rev, spec.hf_path
    );
    let hf_origin = format!(
        "https://huggingface.co/{}/resolve/{}/{}",
        spec.hf_repo, spec.hf_rev, spec.hf_path
    );

    match mirror {
        "hf-mirror" => {
            urls.push(hf_mirror);
            if let Some(ms) = &spec.modelscope_url {
                urls.push(ms.clone());
            }
            urls.push(hf_origin);
        }
        "huggingface" => {
            urls.push(hf_origin);
            urls.push(hf_mirror);
            if let Some(ms) = &spec.modelscope_url {
                urls.push(ms.clone());
            }
        }
        _ => {
            if let Some(ms) = &spec.modelscope_url {
                urls.push(ms.clone());
            }
            urls.push(hf_mirror);
            urls.push(hf_origin);
        }
    }
    urls
}

fn find_installed_file(paths: &AppPaths, cfg: &AppConfig, dest_rel: &str) -> Option<(String, bool)> {
    let primary = paths.models_dir.join(dest_rel);
    if primary.is_file() {
        return Some((primary.to_string_lossy().to_string(), false));
    }
    if let Some(cm) = cfg
        .comfyui_models_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let root = PathBuf::from(cm);
        let direct = root.join(dest_rel);
        if direct.is_file() {
            return Some((direct.to_string_lossy().to_string(), true));
        }
        // 也检查同文件名落在 ComfyUI 常见同义子目录下（如 unet / clip）
        if let Some(fname) = Path::new(dest_rel).file_name() {
            for alt_sub in ["diffusion_models", "unet", "text_encoders", "clip", "vae", "vae_approx", "loras", "upscale_models"] {
                let candidate = root.join(alt_sub).join(fname);
                if candidate.is_file() {
                    return Some((candidate.to_string_lossy().to_string(), true));
                }
            }
        }
    }
    None
}

/// 安全删除便携 models/ 目录内的单个权重文件（绝不误删外部 ComfyUI 目录文件）
pub fn delete_local_model_file(paths: &AppPaths, dest_rel: &str) -> AppResult<()> {
    let cleaned = dest_rel.trim().replace('\\', "/");
    if cleaned.is_empty() || cleaned.starts_with('/') || cleaned.contains("..") || cleaned.contains(':') {
        return Err(AppError::msg("非法的模型相对路径"));
    }
    let target = paths.models_dir.join(&cleaned);
    if !target.is_file() {
        return Err(AppError::msg("本地模型目录中未找到该文件（外部复用目录文件受保护，不会删除）"));
    }
    std::fs::remove_file(&target)
        .map_err(|e| AppError::msg(format!("删除模型文件失败：{e}")))?;
    // 同时清理可能残留的断点续传分片
    let part = target.with_extension("safetensors.part");
    if part.is_file() {
        let _ = std::fs::remove_file(part);
    }
    Ok(())
}

/// 统计便携 models/ 目录下的已下载权重总占用
pub fn compute_models_storage(paths: &AppPaths, cfg: &AppConfig) -> ModelsStorageSummary {
    fn walk_dir(dir: &Path, depth: usize, bytes: &mut u64, count: &mut usize) {
        if depth > 3 {
            return;
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk_dir(&p, depth + 1, bytes, count);
                } else if let Ok(meta) = entry.metadata() {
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

pub fn build_model_packs(
    paths: &AppPaths,
    cfg: &AppConfig,
    recommended_pack_id: &str,
) -> Vec<ModelPackInfo> {
    let vae_video_int8 = ModelFileSpec {
        id: "vae_video_int8".into(),
        label: "视频解码器 (INT8)".into(),
        dest_rel: "vae/minimax_h3_video_vae_int8_convrot.safetensors".into(),
        bytes: 2_811_065_184,
        sha256: Some("52a2c8c73583c86e4f41cdcce3a6ad0ea562987bc0bf3d60a0cef5f5c8e60c0e".into()),
        modelscope_url: Some("https://www.modelscope.cn/models/Comfy-Org/MiniMax-H3/resolve/master/vae/minimax_h3_video_vae_int8_convrot.safetensors".into()),
        hf_repo: "Comfy-Org/MiniMax-H3".into(),
        hf_path: "vae/minimax_h3_video_vae_int8_convrot.safetensors".into(),
        hf_rev: "main".into(),
        installed: false,
        installed_location: None,
        is_external: false,
    };
    let vae_audio = ModelFileSpec {
        id: "vae_audio".into(),
        label: "原生音轨解码器 (Audio VAE)".into(),
        dest_rel: "vae/minimax_h3_audio_vae_fp32.safetensors".into(),
        bytes: 605_254_808,
        sha256: Some("8e505d95dd1561d47abd43d4238fd40d9bb1ae9e147ed0a4cba778d76ae4db48".into()),
        modelscope_url: Some("https://www.modelscope.cn/models/Comfy-Org/MiniMax-H3/resolve/master/vae/minimax_h3_audio_vae_fp32.safetensors".into()),
        hf_repo: "Comfy-Org/MiniMax-H3".into(),
        hf_path: "vae/minimax_h3_audio_vae_fp32.safetensors".into(),
        hf_rev: "main".into(),
        installed: false,
        installed_location: None,
        is_external: false,
    };
    let preview_tae = ModelFileSpec {
        id: "preview_tae".into(),
        label: "实时预览解码器 (TAE)".into(),
        dest_rel: "vae_approx/taeh3_decoder_int8.safetensors".into(),
        bytes: 10_380_000,
        sha256: None,
        modelscope_url: None,
        hf_repo: "sfumato-ai/taeh3".into(),
        hf_path: "taeh3_decoder_int8.safetensors".into(),
        hf_rev: "main".into(),
        installed: false,
        installed_location: None,
        is_external: false,
    };

    let raw_packs: Vec<(&str, &str, &str, &str, &str, u32, Vec<ModelFileSpec>)> = vec![
        (
            "video_core_int4",
            "MiniMax-H3 视频核心包（INT4 普适版）",
            "适合 6–16 GB 显卡，体积更小、显存更省，完整支持参考主体、文生/图生视频与原生立体声",
            "8-16G 推荐",
            "core",
            6,
            vec![
                ModelFileSpec {
                    id: "ref2va_int4".into(),
                    label: "Ref2VA 视频主模型 (INT4)".into(),
                    dest_rel: "diffusion_models/minimax-h3-ref2va-int4.safetensors".into(),
                    bytes: 11_773_627_872,
                    sha256: Some("f058e417066074ff6d523c7ccfc839a5766b7721a78629d539b4881b71acff17".into()),
                    modelscope_url: None,
                    hf_repo: "sfumato-ai/MiniMax-H3-INT4".into(),
                    hf_path: "dit/minimax-h3-ref2va-int4.safetensors".into(),
                    hf_rev: "8d84e5ea06fcb341efb78478c2f5a947452f34d9".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
                ModelFileSpec {
                    id: "qwen3vl_int4".into(),
                    label: "Qwen3-VL 32B 文本编码器 (INT4)".into(),
                    dest_rel: "text_encoders/qwen3vl_32b_minimax_h3_int4.safetensors".into(),
                    bytes: 14_725_124_160,
                    sha256: Some("55aa13b2a012ca32f09f1c898e93f66344f3b897559068d11733dabff6ac0a6b".into()),
                    modelscope_url: None,
                    hf_repo: "sfumato-ai/MiniMax-H3-INT4".into(),
                    hf_path: "text_encoders/qwen3vl_32b_minimax_h3_int4.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
                vae_video_int8.clone(),
                vae_audio.clone(),
                preview_tae.clone(),
            ],
        ),
        (
            "video_core_int8",
            "MiniMax-H3 视频核心包（INT8 满血版）",
            "适合 24 GB 显卡（如 RTX 3090/4090/5090），支持国内高速源直连，画质与速度双旗舰",
            "24G 旗舰",
            "core",
            16,
            vec![
                ModelFileSpec {
                    id: "ref2va_int8".into(),
                    label: "Ref2VA 视频主模型 (INT8)".into(),
                    dest_rel: "diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors".into(),
                    bytes: 20_970_379_616,
                    sha256: Some("9255f52b6677845ad238f20dfaafa94727053694127ab7f255c048f0f9365779".into()),
                    modelscope_url: Some("https://www.modelscope.cn/models/Comfy-Org/MiniMax-H3/resolve/master/diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors".into()),
                    hf_repo: "Comfy-Org/MiniMax-H3".into(),
                    hf_path: "diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
                ModelFileSpec {
                    id: "qwen3vl_int8".into(),
                    label: "Qwen3-VL 32B 文本编码器 (INT8)".into(),
                    dest_rel: "text_encoders/qwen3vl_32b_minimax_h3_int8_convrot.safetensors".into(),
                    bytes: 27_141_342_152,
                    sha256: Some("bc2ced0fbea64757fa9acddccfc0b3f4819d1dcf1da6c124d690d368be283923".into()),
                    modelscope_url: Some("https://www.modelscope.cn/models/Comfy-Org/MiniMax-H3/resolve/master/text_encoders/qwen3vl_32b_minimax_h3_int8_convrot.safetensors".into()),
                    hf_repo: "Comfy-Org/MiniMax-H3".into(),
                    hf_path: "text_encoders/qwen3vl_32b_minimax_h3_int8_convrot.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
                vae_video_int8,
                vae_audio,
                preview_tae,
            ],
        ),
        (
            "turbo_loras",
            "极速出片加速包（6 步 / 8 步 LoRA）",
            "强烈推荐：将单镜采样步数从 25 步降至 6–8 步，提速 3–4 倍，秒级预览构图与节奏",
            "强烈推荐",
            "turbo",
            6,
            vec![
                ModelFileSpec {
                    id: "pika_ref2va_6step".into(),
                    label: "Pika Flex Ref2VA 6 步加速".into(),
                    dest_rel: "loras/pika_h3_flex_ref2va_v1_bf16.safetensors".into(),
                    bytes: 2_008_000_000,
                    sha256: None,
                    modelscope_url: Some("https://www.modelscope.cn/models/Pika-Labs/Pika-H3-Flex/resolve/master/comfy/loras/pika_h3_flex_ref2va_comfy_bf16.safetensors".into()),
                    hf_repo: "Pika-Labs/Pika-H3-Flex".into(),
                    hf_path: "comfy/loras/pika_h3_flex_ref2va_comfy_bf16.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
                ModelFileSpec {
                    id: "fl2v_turbo_8step".into(),
                    label: "FL2V 首尾帧 8 步加速".into(),
                    dest_rel: "loras/minimax_h3_fl2v_turbo_8step_v1.0_768p_comfyui_bf16.safetensors".into(),
                    bytes: 2_008_000_000,
                    sha256: None,
                    modelscope_url: Some("https://www.modelscope.cn/models/lightx2v/Minimax-h3-Turbo/resolve/master/minimax_h3_fl2v_turbo_8step_v1.0_768p_comfyui_bf16.safetensors".into()),
                    hf_repo: "lightx2v/Minimax-h3-Turbo".into(),
                    hf_path: "minimax_h3_fl2v_turbo_8step_v1.0_768p_comfyui_bf16.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
            ],
        ),
        (
            "upscale_relayvsr",
            "2x 极速超清增强包（RelayVSR）",
            "单镜 3 秒完成 2x 无损高清放大，自动保留原帧率与音轨，兼容 3 GB 显存",
            "2x 超清",
            "upscale",
            4,
            vec![
                ModelFileSpec {
                    id: "relayvsr_x2".into(),
                    label: "RelayVSR x2 超分主模型".into(),
                    dest_rel: "upscale_models/relayvsr_x2_lightx2v_int8_convrot.safetensors".into(),
                    bytes: 5_165_000_000,
                    sha256: None,
                    modelscope_url: None,
                    hf_repo: "sfumato-ai/RelayVSR".into(),
                    hf_path: "upscale_models/relayvsr_x2_lightx2v_int8_convrot.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
                ModelFileSpec {
                    id: "relayvsr_vae".into(),
                    label: "RelayVSR Flash VAE".into(),
                    dest_rel: "vae/relayvsr_flash_vae_x2_fp32.safetensors".into(),
                    bytes: 129_000_000,
                    sha256: None,
                    modelscope_url: None,
                    hf_repo: "sfumato-ai/RelayVSR".into(),
                    hf_path: "vae/relayvsr_flash_vae_x2_fp32.safetensors".into(),
                    hf_rev: "main".into(),
                    installed: false,
                    installed_location: None,
                    is_external: false,
                },
            ],
        ),
        (
            "image_workshop_ostris",
            "静帧出图解码器（Ostris 2D Image VAE）",
            "工作坊快速生成角色定妆照、场景底图与最高 4K 静帧海报必需解码器",
            "工作坊",
            "image",
            6,
            vec![ModelFileSpec {
                id: "ostris_image_vae".into(),
                label: "Ostris 2D Image VAE (FP16)".into(),
                dest_rel: "vae/ostris_h3_image_vae_fp16.safetensors".into(),
                bytes: 1_191_000_000,
                sha256: None,
                modelscope_url: Some("https://www.modelscope.cn/models/ostris/ostris_h3_image_vae/resolve/master/ostris_h3_image_vae_fp16.safetensors".into()),
                hf_repo: "ostris/ostris_h3_image_vae".into(),
                hf_path: "ostris_h3_image_vae_fp16.safetensors".into(),
                hf_rev: "main".into(),
                installed: false,
                installed_location: None,
                is_external: false,
            }],
        ),
    ];

    raw_packs
        .into_iter()
        .map(|(id, title, subtitle, badge, cat, min_vram, mut files)| {
            let mut total_bytes = 0u64;
            let mut installed_bytes = 0u64;
            for f in &mut files {
                total_bytes += f.bytes;
                if let Some((loc, is_ext)) = find_installed_file(paths, cfg, &f.dest_rel) {
                    f.installed = true;
                    f.installed_location = Some(loc);
                    f.is_external = is_ext;
                    installed_bytes += f.bytes;
                }
            }
            let installed = files.iter().all(|f| f.installed);
            ModelPackInfo {
                id: id.to_string(),
                title: title.to_string(),
                subtitle: subtitle.to_string(),
                badge: badge.to_string(),
                category: cat.to_string(),
                min_vram_gb: min_vram,
                total_bytes,
                installed_bytes,
                installed,
                recommended: id == recommended_pack_id || id == "turbo_loras",
                files,
            }
        })
        .collect()
}
