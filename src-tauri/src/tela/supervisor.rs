//! TELA Serve 长驻进程管理器：
//! - 动态选择 loopback 空闲端口与随机 Bearer Token
//! - 通过 Win32 Job Object 绑定子进程，防止强杀/崩溃残留显存
//! - 支持冷参数指纹检测，按需优雅重启引擎

use std::collections::VecDeque;
use std::net::TcpListener;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::error::{AppError, AppResult};
use crate::paths::{AppConfig, AppPaths};
use crate::tela::doctor::scan_model_inventory;
use crate::tela::job_object::WinJobObject;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub running: bool,
    pub ready: bool,
    pub port: u16,
    pub vram_loaded: bool,
    pub vram_free_mb: u64,
    pub vram_total_mb: u64,
    pub gpu_name: String,
    pub active_jobs: u32,
    pub queued_jobs: u32,
    pub default_model: String,
    pub last_error: Option<String>,
    pub recent_logs: Vec<String>,
}

struct RunningServer {
    child: Child,
    port: u16,
    api_key: String,
    fingerprint: String,
    default_model: String,
    _job_obj: Option<WinJobObject>,
}

pub struct TelaSupervisor {
    paths: AppPaths,
    http: reqwest::Client,
    inner: Mutex<Option<RunningServer>>,
    logs: Arc<Mutex<VecDeque<String>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl TelaSupervisor {
    pub fn new(paths: AppPaths) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("reqwest client build");

        Self {
            paths,
            http,
            inner: Mutex::new(None),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(120))),
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub async fn connection_info(&self) -> Option<(u16, String)> {
        let guard = self.inner.lock().await;
        guard.as_ref().map(|s| (s.port, s.api_key.clone()))
    }

    fn compute_fingerprint(&self, cfg: &AppConfig, default_ckpt: &str, vae_fp16: bool) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}",
            self.paths.effective_tela_bin(cfg).display(),
            cfg.comfyui_models_dir.as_deref().unwrap_or("off"),
            cfg.vram_budget,
            cfg.ram_budget,
            cfg.quant_profile,
            if vae_fp16 { "fp16" } else { "int8" },
            cfg.idle_unload_seconds,
            default_ckpt
        )
    }

    pub async fn ensure_started(&self, cfg: &AppConfig) -> AppResult<(u16, String)> {
        let inv = scan_model_inventory(&self.paths, cfg);
        let use_vae_fp16 = cfg.video_vae_precision == "fp16" && inv.has_video_vae_fp16;
        let default_ckpt = inv
            .default_ref2va
            .or(inv.default_fl2va)
            .ok_or_else(|| AppError::msg("未找到可用的视频主模型，请先在「模型中心」下载或关联已有模型目录"))?;

        let fp = self.compute_fingerprint(cfg, &default_ckpt, use_vae_fp16);

        {
            let mut guard = self.inner.lock().await;
            if let Some(srv) = guard.as_mut() {
                // 检查进程是否依然存活且启动指纹未变
                if srv.child.try_wait().ok().flatten().is_none() && srv.fingerprint == fp {
                    return Ok((srv.port, srv.api_key.clone()));
                }
                // 需要重启
                let _ = srv.child.kill().await;
                *guard = None;
            }
        }

        self.start_fresh(cfg, &default_ckpt, use_vae_fp16, fp).await
    }

    pub async fn restart(&self, cfg: &AppConfig) -> AppResult<(u16, String)> {
        self.stop().await;
        self.ensure_started(cfg).await
    }

    pub async fn stop(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(mut srv) = guard.take() {
            let _ = srv.child.kill().await;
            let _ = srv.child.wait().await;
        }
    }

    async fn start_fresh(
        &self,
        cfg: &AppConfig,
        default_ckpt: &str,
        use_vae_fp16: bool,
        fingerprint: String,
    ) -> AppResult<(u16, String)> {
        let tela_bin = self.paths.effective_tela_bin(cfg);
        if !tela_bin.exists() {
            return Err(AppError::msg(format!(
                "引擎程序缺失: {}",
                tela_bin.display()
            )));
        }

        let port = pick_free_port()?;
        let api_key: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(32)
            .map(char::from)
            .collect();

        let mut args: Vec<String> = vec![
            "serve".into(),
            "--checkpoint".into(),
            default_ckpt.to_string(),
            "--start-free".into(),
            "--allow-local-paths".into(),
            "--listen".into(),
            format!("127.0.0.1:{port}"),
            "--pix-fmt".into(),
            "yuv420p".into(),
            "--idle-unload-seconds".into(),
            cfg.idle_unload_seconds.to_string(),
        ];

        if !cfg.vram_budget.trim().is_empty() && cfg.vram_budget != "auto" {
            args.push("--vram-budget".into());
            args.push(cfg.vram_budget.clone());
        }
        if !cfg.ram_budget.trim().is_empty() && cfg.ram_budget != "auto" {
            args.push("--ram-budget".into());
            args.push(cfg.ram_budget.clone());
        }
        if cfg.quant_profile == "w4a8" {
            args.push("--quant".into());
            args.push("dit=w4a8".into());
        } else if cfg.quant_profile == "nvfp4" {
            args.push("--quant".into());
            args.push("dit=nvfp4".into());
        }
        if use_vae_fp16 {
            args.push("--quant".into());
            args.push("vae-video-dec=fp16".into());
        }
        if let Some(pk) = cfg.plato_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--plato-key".into());
            args.push(pk.to_string());
        }

        let mut cmd = Command::new(&tela_bin);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        for (k, v) in self.paths.build_tela_env(cfg, Some(&api_key)) {
            cmd.env(k, v);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::msg(format!("启动 TELA 推理引擎失败: {e}")))?;

        let job_obj = WinJobObject::new();
        if let (Some(jo), Some(pid)) = (&job_obj, child.id()) {
            jo.assign_pid(pid);
        }

        // 后台回收 stderr 日志，供诊断与友好报错翻译
        if let Some(stderr) = child.stderr.take() {
            let logs = self.logs.clone();
            let last_err = self.last_error.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim().to_string();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if trimmed.to_ascii_lowercase().contains("error")
                        || trimmed.to_ascii_lowercase().contains("out of memory")
                    {
                        *last_err.lock().await = Some(trimmed.clone());
                    }
                    let mut buf = logs.lock().await;
                    if buf.len() >= 100 {
                        buf.pop_front();
                    }
                    buf.push_back(trimmed);
                }
            });
        }
        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout).lines();
                while let Ok(Some(_)) = reader.next_line().await {}
            });
        }

        {
            let mut guard = self.inner.lock().await;
            *guard = Some(RunningServer {
                child,
                port,
                api_key: api_key.clone(),
                fingerprint,
                default_model: default_ckpt.to_string(),
                _job_obj: job_obj,
            });
        }
        *self.last_error.lock().await = None;

        // 轮询 /health 直到就绪（--start-free 下通常 0.5–2 秒即可就绪）
        let health_url = format!("http://127.0.0.1:{port}/health");
        for _ in 0..80 {
            if let Ok(resp) = self.http.get(&health_url).send().await {
                if resp.status().is_success() {
                    return Ok((port, api_key));
                }
            }
            // 检查是否已提前崩溃退出
            {
                let mut guard = self.inner.lock().await;
                if let Some(srv) = guard.as_mut() {
                    if let Ok(Some(status)) = srv.child.try_wait() {
                        let tail = self.logs.lock().await.iter().cloned().collect::<Vec<_>>().join(" | ");
                        *guard = None;
                        return Err(AppError::msg(format!(
                            "引擎启动中断（退出码 {}）：{}",
                            status.code().unwrap_or(-1),
                            if tail.is_empty() { "请检查驱动或模型完整性".to_string() } else { tail }
                        )));
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        Err(AppError::msg("引擎启动超时，请检查硬件状态或重启应用"))
    }

    pub async fn status(&self) -> EngineStatus {
        let (running, port, tracked_model) = {
            let mut guard = self.inner.lock().await;
            if let Some(srv) = guard.as_mut() {
                if srv.child.try_wait().ok().flatten().is_none() {
                    (true, srv.port, srv.default_model.clone())
                } else {
                    *guard = None;
                    (false, 0, String::new())
                }
            } else {
                (false, 0, String::new())
            }
        };

        let recent_logs = self.logs.lock().await.iter().cloned().collect::<Vec<_>>();
        let last_error = self.last_error.lock().await.clone();

        if !running {
            return EngineStatus {
                running: false,
                ready: false,
                port: 0,
                vram_loaded: false,
                vram_free_mb: 0,
                vram_total_mb: 0,
                gpu_name: String::new(),
                active_jobs: 0,
                queued_jobs: 0,
                default_model: String::new(),
                last_error,
                recent_logs,
            };
        }

        let url = format!("http://127.0.0.1:{port}/health");
        if let Ok(resp) = self.http.get(&url).send().await {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                let ready = val.get("ready").and_then(|v| v.as_bool()).unwrap_or(true);
                let vram_loaded = val
                    .get("vram_loaded")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let vram_free_mb = val
                    .get("vram_free_mb")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let vram_total_mb = val
                    .get("vram_total_mb")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let gpu_name = val
                    .get("gpu")
                    .and_then(|v| v.as_str())
                    .or_else(|| val.get("gpu_name").and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string();
                let active_jobs = val
                    .get("jobs_in_progress")
                    .or_else(|| val.get("active_jobs"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                let queued_jobs = val
                    .get("jobs_queued")
                    .or_else(|| val.get("queued_jobs"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                let default_model = val
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or(tracked_model);

                return EngineStatus {
                    running: true,
                    ready,
                    port,
                    vram_loaded,
                    vram_free_mb,
                    vram_total_mb,
                    gpu_name,
                    active_jobs,
                    queued_jobs,
                    default_model,
                    last_error,
                    recent_logs,
                };
            }
        }

        EngineStatus {
            running: true,
            ready: false,
            port,
            vram_loaded: false,
            vram_free_mb: 0,
            vram_total_mb: 0,
            gpu_name: String::new(),
            active_jobs: 0,
            queued_jobs: 0,
            default_model: tracked_model,
            last_error,
            recent_logs,
        }
    }

    pub async fn free_vram(&self) -> AppResult<serde_json::Value> {
        let (port, key) = {
            let guard = self.inner.lock().await;
            let srv = guard
                .as_ref()
                .ok_or_else(|| AppError::msg("引擎当前未启动"))?;
            (srv.port, srv.api_key.clone())
        };
        let url = format!("http://127.0.0.1:{port}/free");
        let resp = self
            .http
            .post(&url)
            .header("Authorization", format!("Bearer {key}"))
            .header("Content-Length", "0")
            .send()
            .await?;
        let val = resp.json::<serde_json::Value>().await.unwrap_or(serde_json::json!({"ok": true}));
        Ok(val)
    }

    pub async fn list_refmods(&self, cfg: &AppConfig) -> AppResult<Vec<String>> {
        let inv = scan_model_inventory(&self.paths, cfg);
        Ok(inv
            .refmods
            .into_iter()
            .map(|n| n.trim_end_matches(".safetensors").to_string())
            .collect())
    }
}

fn pick_free_port() -> AppResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| AppError::msg(format!("无法分配本地引擎端口: {e}")))?;
    Ok(listener.local_addr()?.port())
}
