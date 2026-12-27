use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
    #[serde(default)]
    pub token: String,
    /// "read_only" | "full"
    #[serde(default = "default_mcp_access_mode")]
    pub access_mode: String,
}

pub const MCP_DEFAULT_PORT: u16 = 39528;

fn default_mcp_port() -> u16 {
    MCP_DEFAULT_PORT
}

fn default_mcp_access_mode() -> String {
    "full".to_string()
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_mcp_port(),
            token: String::new(),
            access_mode: default_mcp_access_mode(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default)]
    pub comfyui_models_dir: Option<String>,
    #[serde(default = "default_auto")]
    pub vram_budget: String,
    #[serde(default = "default_auto")]
    pub ram_budget: String,
    #[serde(default = "default_auto")]
    pub quant_profile: String,
    #[serde(default = "default_idle_unload")]
    pub idle_unload_seconds: u32,
    #[serde(default = "default_mirror")]
    pub download_mirror: String,
    #[serde(default)]
    pub plato_key: Option<String>,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub custom_tela_bin: Option<String>,
    #[serde(default)]
    pub mcp: McpConfig,
}

fn default_auto() -> String {
    "auto".to_string()
}

fn default_idle_unload() -> u32 {
    300
}

fn default_mirror() -> String {
    "modelscope".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            comfyui_models_dir: None,
            vram_budget: default_auto(),
            ram_budget: default_auto(),
            quant_profile: default_auto(),
            idle_unload_seconds: default_idle_unload(),
            download_mirror: default_mirror(),
            plato_key: None,
            onboarding_completed: false,
            custom_tela_bin: None,
            mcp: McpConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPathsInfo {
    pub portable: bool,
    pub root_dir: String,
    pub models_dir: String,
    pub projects_dir: String,
    pub outputs_dir: String,
    pub data_dir: String,
    pub tela_bin: String,
    pub tela_runtime_dir: String,
    pub ffmpeg_bin: String,
    pub ffprobe_bin: String,
    pub has_tela_bin: bool,
    pub has_ffmpeg: bool,
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub portable: bool,
    pub root_dir: PathBuf,
    pub models_dir: PathBuf,
    pub projects_dir: PathBuf,
    pub outputs_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub spill_dir: PathBuf,
    pub live_preview_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub config_path: PathBuf,
    pub tela_runtime_dir: PathBuf,
    pub tela_bin: PathBuf,
    pub ffmpeg_bin: PathBuf,
    pub ffprobe_bin: PathBuf,
}

impl AppPaths {
    pub fn discover() -> AppResult<Self> {
        let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        let exe_dir = exe_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        // 1. 优先检查便携模式标记（exe 同级存在 portable.flag 或 runtime/tela/bin/tela.exe）
        let is_portable = exe_dir.join("portable.flag").exists()
            || exe_dir.join("runtime").join("tela").join("bin").join("tela.exe").exists();

        let root_dir = if let Ok(override_root) = std::env::var("TELA_STUDIO_ROOT") {
            PathBuf::from(override_root)
        } else if is_portable {
            exe_dir.clone()
        } else {
            // 开发模式：落在仓库根目录下 .dev-runtime，绝不污染 C 盘
            find_dev_repo_root(&exe_dir)
                .map(|r| r.join(".dev-runtime"))
                .unwrap_or_else(|| exe_dir.join(".dev-runtime"))
        };

        let portable_tela_runtime = root_dir.join("runtime").join("tela");
        let (tela_runtime_dir, tela_bin) = if portable_tela_runtime.join("bin").join("tela.exe").exists() {
            (
                portable_tela_runtime.clone(),
                portable_tela_runtime.join("bin").join("tela.exe"),
            )
        } else if let Some(dev_tela) = find_dev_tela_runtime() {
            (dev_tela.clone(), dev_tela.join("bin").join("tela.exe"))
        } else {
            (
                portable_tela_runtime.clone(),
                portable_tela_runtime.join("bin").join("tela.exe"),
            )
        };

        // 模型主目录：便携模式用 <AppRoot>/models；开发模式优先复用 TELA_MODELS / L:\pack\tela\models
        let models_dir = if is_portable {
            root_dir.join("models")
        } else if let Ok(env_models) = std::env::var("TELA_MODELS") {
            if !env_models.trim().is_empty() && Path::new(&env_models).exists() {
                PathBuf::from(env_models)
            } else if Path::new(r"L:\pack\tela\models").exists() {
                PathBuf::from(r"L:\pack\tela\models")
            } else {
                root_dir.join("models")
            }
        } else if Path::new(r"L:\pack\tela\models").exists() {
            PathBuf::from(r"L:\pack\tela\models")
        } else {
            root_dir.join("models")
        };

        let projects_dir = root_dir.join("projects");
        let outputs_dir = root_dir.join("outputs");
        let data_dir = root_dir.join("data");
        let cache_dir = data_dir.join("cache");
        let spill_dir = data_dir.join("spill");
        let live_preview_dir = data_dir.join("live_preview");
        let logs_dir = data_dir.join("logs");
        let config_path = data_dir.join("config.json");

        let (ffmpeg_bin, ffprobe_bin) = resolve_ffmpeg_binaries(&root_dir);

        let paths = Self {
            portable: is_portable,
            root_dir,
            models_dir,
            projects_dir,
            outputs_dir,
            data_dir,
            cache_dir,
            spill_dir,
            live_preview_dir,
            logs_dir,
            config_path,
            tela_runtime_dir,
            tela_bin,
            ffmpeg_bin,
            ffprobe_bin,
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn ensure_dirs(&self) -> AppResult<()> {
        for dir in [
            &self.root_dir,
            &self.models_dir,
            &self.projects_dir,
            &self.outputs_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.spill_dir,
            &self.live_preview_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        for sub in [
            "diffusion_models",
            "text_encoders",
            "vae",
            "vae_approx",
            "upscale_models",
            "latent_upscale_models",
            "loras",
            "refmods",
            "plato_keys",
            "dials",
        ] {
            let _ = fs::create_dir_all(self.models_dir.join(sub));
        }
        Ok(())
    }

    pub fn load_config(&self) -> AppConfig {
        if let Ok(raw) = fs::read_to_string(&self.config_path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
                return cfg;
            }
        }
        let mut cfg = AppConfig::default();
        // 开发环境首次启动自动关联本机已有 COMFYUI_MODELS，避免重复下载
        if !self.portable {
            if let Ok(cm) = std::env::var("COMFYUI_MODELS") {
                if !cm.trim().is_empty() && cm.to_lowercase() != "off" && Path::new(&cm).exists() {
                    cfg.comfyui_models_dir = Some(cm);
                }
            } else if Path::new(r"L:\ai_models").exists() {
                cfg.comfyui_models_dir = Some(r"L:\ai_models".to_string());
            }
        }
        let _ = self.save_config(&cfg);
        cfg
    }

    pub fn save_config(&self, cfg: &AppConfig) -> AppResult<()> {
        fs::create_dir_all(&self.data_dir)?;
        let text = serde_json::to_string_pretty(cfg)?;
        let tmp = self.config_path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.config_path)?;
        Ok(())
    }

    pub fn effective_tela_bin(&self, cfg: &AppConfig) -> PathBuf {
        if let Some(custom) = &cfg.custom_tela_bin {
            let p = PathBuf::from(custom.trim());
            if p.exists() {
                return p;
            }
        }
        self.tela_bin.clone()
    }

    /// 构造完全隔离的便携子进程环境变量，杜绝 tela 回落到 C:\Users\<user>\.tela 或 .cache
    pub fn build_tela_env(&self, cfg: &AppConfig, api_key: Option<&str>) -> Vec<(String, String)> {
        let mut envs = vec![
            ("TELA_MODELS".to_string(), self.models_dir.to_string_lossy().to_string()),
            ("TELA_CACHE".to_string(), self.cache_dir.to_string_lossy().to_string()),
            ("TELA_SPILL_DIR".to_string(), self.spill_dir.to_string_lossy().to_string()),
            ("TELA_OUTPUT_DIR".to_string(), self.outputs_dir.to_string_lossy().to_string()),
            ("TELA_FFMPEG".to_string(), self.ffmpeg_bin.to_string_lossy().to_string()),
            ("TELA_FFPROBE".to_string(), self.ffprobe_bin.to_string_lossy().to_string()),
            ("HF_HOME".to_string(), "off".to_string()),
            ("HF_HUB_CACHE".to_string(), "off".to_string()),
            ("TELA_OFFLINE".to_string(), "1".to_string()),
        ];

        let comfy_dir = cfg
            .comfyui_models_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && Path::new(s).exists())
            .unwrap_or("off");
        envs.push(("COMFYUI_MODELS".to_string(), comfy_dir.to_string()));

        if let Some(key) = api_key {
            if !key.is_empty() {
                envs.push(("TELA_API_KEY".to_string(), key.to_string()));
            }
        }

        // 将 runtime/tela/bin 与 runtime/ffmpeg 注入子进程 PATH 首位，保证 DLL 与外部媒体命令优先命中便携版本
        let mut path_parts: Vec<String> = Vec::new();
        if let Some(tela_bin_dir) = self.effective_tela_bin(cfg).parent() {
            path_parts.push(tela_bin_dir.to_string_lossy().to_string());
        }
        if let Some(ff_dir) = self.ffmpeg_bin.parent() {
            let s = ff_dir.to_string_lossy().to_string();
            if !s.is_empty() && !path_parts.contains(&s) {
                path_parts.push(s);
            }
        }
        if let Ok(sys_path) = std::env::var("PATH") {
            path_parts.push(sys_path);
        }
        envs.push(("PATH".to_string(), path_parts.join(";")));
        envs
    }

    pub fn info(&self, cfg: &AppConfig) -> AppPathsInfo {
        let tela_bin = self.effective_tela_bin(cfg);
        AppPathsInfo {
            portable: self.portable,
            root_dir: self.root_dir.to_string_lossy().to_string(),
            models_dir: self.models_dir.to_string_lossy().to_string(),
            projects_dir: self.projects_dir.to_string_lossy().to_string(),
            outputs_dir: self.outputs_dir.to_string_lossy().to_string(),
            data_dir: self.data_dir.to_string_lossy().to_string(),
            tela_bin: tela_bin.to_string_lossy().to_string(),
            tela_runtime_dir: self.tela_runtime_dir.to_string_lossy().to_string(),
            ffmpeg_bin: self.ffmpeg_bin.to_string_lossy().to_string(),
            ffprobe_bin: self.ffprobe_bin.to_string_lossy().to_string(),
            has_tela_bin: tela_bin.exists(),
            has_ffmpeg: self.ffmpeg_bin.exists() && self.ffprobe_bin.exists(),
        }
    }

    /// 校验并解析项目内相对路径，防止路径穿越
    pub fn resolve_safe_rel_path(&self, rel: &str) -> AppResult<PathBuf> {
        let cleaned = rel.trim().replace('\\', "/");
        if cleaned.is_empty() || cleaned.starts_with('/') || cleaned.contains("..") || cleaned.contains(':') {
            return Err(AppError::msg("非法文件路径"));
        }
        let target = self.root_dir.join(&cleaned);
        Ok(target)
    }

    pub fn to_rel_path(&self, abs: &Path) -> Option<String> {
        abs.strip_prefix(&self.root_dir)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
    }
}

fn find_dev_repo_root(start: &Path) -> Option<PathBuf> {
    let mut cur = start.to_path_buf();
    for _ in 0..8 {
        if cur.join("package.json").exists() && cur.join("src-tauri").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn find_dev_tela_runtime() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from(r"L:\pack\tela\runtime"),
        PathBuf::from(r"D:\pack\tela\runtime"),
    ];
    for c in candidates {
        if c.join("bin").join("tela.exe").exists() {
            return Some(c);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for entry in path_var.split(';') {
            let bin_dir = PathBuf::from(entry.trim());
            if bin_dir.join("tela.exe").exists() {
                return bin_dir.parent().map(Path::to_path_buf).or(Some(bin_dir));
            }
        }
    }
    None
}

fn resolve_ffmpeg_binaries(root_dir: &Path) -> (PathBuf, PathBuf) {
    let portable_dir = root_dir.join("runtime").join("ffmpeg");
    let p_ff = portable_dir.join("ffmpeg.exe");
    let p_fp = portable_dir.join("ffprobe.exe");
    if p_ff.exists() && p_fp.exists() {
        return (p_ff, p_fp);
    }

    // 回退系统已安装的 ffmpeg / ffprobe
    if let Ok(path_var) = std::env::var("PATH") {
        for entry in path_var.split(';') {
            let dir = PathBuf::from(entry.trim());
            let ff = dir.join("ffmpeg.exe");
            let fp = dir.join("ffprobe.exe");
            if ff.exists() && fp.exists() {
                return (ff, fp);
            }
        }
    }

    let c_ff = PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe");
    let c_fp = PathBuf::from(r"C:\ffmpeg\bin\ffprobe.exe");
    if c_ff.exists() && c_fp.exists() {
        return (c_ff, c_fp);
    }

    (p_ff, p_fp)
}
