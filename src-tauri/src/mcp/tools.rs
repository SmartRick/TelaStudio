//! TELA Studio MCP 工具注册表与执行器。
//!
//! 覆盖五大领域共 40 个结构化工具：
//! - 系统、算力、配置与存储维护：tela_get_system_status / tela_list_models / tela_list_model_packs /
//!   tela_get_config / tela_update_config / tela_engine_control / tela_cancel_render /
//!   tela_get_task_status / tela_get_storage_diagnostics / tela_cleanup_caches
//! - 视觉审片、媒体库与 FFmpeg：tela_inspect_media / tela_list_assets / tela_capture_video_frame /
//!   tela_extract_audio / tela_detect_video_scenes / tela_create_refmod
//! - 全客户端生成历史：tela_history_list / tela_history_get / tela_history_delete
//! - 导演台全链路编排：tela_director_list_projects / get / create / duplicate / update / delete /
//!   manage_assets / arrange_shots / manage_takes / manage_audio_tracks / validate_project /
//!   render_shot / upscale_take / export_movie
//! - 工作坊与快速创作：tela_generate_workshop_image / tela_quick_run_video / tela_quick_run_image /
//!   tela_quick_upscale_video / tela_list_quick_outputs / tela_quick_delete_output / tela_quick_promote_to_project

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use base64::Engine as _;
use futures_util::StreamExt;
use regex::Regex;
use serde_json::{json, Value};
use crate::events::AppEventSink;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::commands::{cleanup_temp_caches_impl, compute_storage_diagnostics};
use crate::error::{AppError, AppResult};
use crate::history::{self, GenerationHistoryQuery, GenerationRecord};
use crate::media::ffmpeg::{self, AudioMixClip};
use crate::media::server::LocalMediaServer;
use crate::models::manager::{build_model_packs, compute_models_storage};
use crate::paths::{AppConfig, AppPaths};
use crate::project::store;
use crate::project::types::{
    DirectorAsset, DirectorAudioClip, DirectorAudioTrack, DirectorMediaRef, DirectorProject,
    DirectorRemakePin, DirectorSharedAssets, DirectorShot, DirectorShotLora, DirectorSourceClip,
};
use crate::quick_lab::{self, QuickImageRequest, QuickVideoRequest};
use crate::tela::client::{self, RenderController, WorkshopImageRequest};
use crate::tela::compiler::{
    compute_canvas_dimensions, snap_minimax_frames, AUTO_WINDOW_TRIGGER_FRAMES,
    MAX_SHOT_DURATION_SEC,
};
use crate::tela::doctor;
use crate::tela::supervisor::TelaSupervisor;

use super::access::{is_tool_allowed, not_allowed_message, McpAccessMode, ToolRisk};
use super::tasks::McpTaskRegistry;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 支持 `async: true` 后台执行及 SSE keepalive 保活的耗时 GPU/FFmpeg 工具清单
pub const ASYNC_CAPABLE_TOOLS: &[&str] = &[
    "tela_quick_run_video",
    "tela_quick_run_image",
    "tela_quick_upscale_video",
    "tela_director_render_shot",
    "tela_director_upscale_take",
    "tela_director_export_movie",
    "tela_generate_workshop_image",
    "tela_create_refmod",
];

pub fn is_long_running_tool(name: &str) -> bool {
    ASYNC_CAPABLE_TOOLS.contains(&name)
}

/// MCP 工具执行共享上下文（可脱离 Tauri State 直接用于单元测试）
#[derive(Clone)]
pub struct McpContext {
    pub app: Option<AppEventSink>,
    pub paths: AppPaths,
    pub config: Arc<RwLock<AppConfig>>,
    pub media_server: Option<LocalMediaServer>,
    pub supervisor: Arc<TelaSupervisor>,
    pub render_ctrl: Arc<RenderController>,
    pub tasks: Arc<McpTaskRegistry>,
}

impl McpContext {
    pub fn emit_projects_changed(&self, project_id: Option<&str>) {
        if let Some(app) = &self.app {
            let _ = app.emit(
                "tela://projects-changed",
                json!({
                    "projectId": project_id,
                    "source": "mcp",
                    "ts": store::now_ms()
                }),
            );
        }
    }
}

pub struct McpToolSpec {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub risk: ToolRisk,
    pub input_schema: Value,
}

pub struct McpToolOutput {
    pub data: Value,
    /// 临时多模态预览图片块（仅传输给调用方 AI 审片，绝不落盘或写入工程 JSON）
    pub images: Vec<(String, String)>, // (mime_type, base64_data)
}

impl McpToolOutput {
    fn json(data: Value) -> Self {
        Self {
            data,
            images: Vec::new(),
        }
    }
}

fn shot_patch_schema() -> Value {
    json!({
        "type": "object",
        "description": "分镜配置对象",
        "properties": {
            "title": { "type": "string" },
            "mode": { "type": "string", "enum": ["t2v", "i2v", "fl2v", "r2v", "v2v", "rv2v"] },
            "prompt": { "type": "string" },
            "durationSec": { "type": "number", "description": "0.5–30 秒（>15 秒自动滑窗长镜）" },
            "startFrame": { "type": ["string", "object", "null"] },
            "endFrame": { "type": ["string", "object", "null"] },
            "continuityFromPrev": { "type": "boolean" },
            "continuityOverlap": { "type": "integer" },
            "continuityRedraw": { "type": "number" },
            "audioMode": { "type": "string", "enum": ["generate", "mute", "source"] },
            "audioOverride": { "type": "boolean" },
            "selectedForRun": { "type": "boolean" },
            "dubMode": { "type": "boolean", "description": "保留源画面无损 AI 配音（与 remakeEnabled 互斥）" },
            "sourceStartSec": { "type": ["number", "null"], "description": "源视频切片起点（秒）" },
            "sourceEndSec": { "type": ["number", "null"], "description": "源视频切片终点（秒）" },
            "remakeEnabled": { "type": "boolean", "description": "开启 Viggle Remake 人物换装/视频编辑（与 dubMode 互斥）" },
            "remakeMode": { "type": "string", "enum": ["swap", "edit"] },
            "remakePins": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["relPath", "frame"],
                    "properties": {
                        "id": { "type": "string" },
                        "relPath": { "type": "string" },
                        "frame": { "type": "integer" }
                    }
                }
            },
            "controlRelPath": { "type": ["string", "null"], "description": "ControlNet-Union v2 控制图/视频相对路径（≤15s INT8/BF16）" },
            "controlStrength": { "type": "number" },
            "controlStart": { "type": "number" },
            "controlEnd": { "type": "number" },
            "maskRelPath": { "type": ["string", "null"] },
            "maskFeather": { "type": "integer" },
            "maskGrow": { "type": "integer" },
            "maskDenoise": { "type": "number" },
            "facefix": { "type": "boolean" },
            "refmodId": { "type": ["string", "null"] },
            "refmodStrength": { "type": "number" },
            "refImageSize": { "type": "string", "enum": ["match", "1024", "1280", "1536", "max"] },
            "loras": { "type": "array", "items": { "type": "object" } }
        }
    })
}

pub fn all_tool_specs() -> Vec<McpToolSpec> {
    vec![
        // --- A. 系统与算力 ---
        McpToolSpec {
            name: "tela_get_system_status",
            title: "获取系统与算力状态",
            description: "获取本机 NVIDIA GPU 型号、显存/内存余量、TELA 引擎运行态、已安装模型概况及导演台工程数量。",
            risk: ToolRisk::Read,
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolSpec {
            name: "tela_list_models",
            title: "查看已安装模型清单",
            description: "列出 TELA Studio 本地及关联目录中已就绪的视频主模型、静帧模型、LoRA、超分器、模型补丁（ControlNet）与 RefMod 角色固定卡。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "category": { "type": "string", "enum": ["all", "diffusion", "lora", "upscaler", "model_patches", "refmod", "vae", "text_encoder"] }
                }
            }),
        },
        McpToolSpec {
            name: "tela_list_model_packs",
            title: "查看模型中心套餐与存储占用",
            description: "列出模型中心全部预设模型组（MiniMax-H3 视频核心/FL2VA/FastH3/NVFP4、Ideogram 4.6/H3-Image 静帧、AnyFlow/pi-H3/CodecOPSD 加速、RelayVSR 2x/4x & SeedVR2 3B/7B & 潜空间 2K 超分、Viggle Remake/ControlNet 编辑控图）的安装状态、推荐方案及本地磁盘占用。",
            risk: ToolRisk::Read,
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolSpec {
            name: "tela_get_config",
            title: "读取引擎与客户端运行配置",
            description: "读取当前显存预算（vramBudget）、内存预算、量化方案（quantProfile）、视频解码精度（videoVaePrecision）、闲置卸载秒数、下载源与关联 ComfyUI 模型目录（不含敏感令牌）。",
            risk: ToolRisk::Read,
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolSpec {
            name: "tela_update_config",
            title: "修改引擎与客户端运行配置",
            description: "修改显存预算（auto/3gb/4gb/6gb/8gb/10gb/12gb/14gb/16gb/24gb）、内存预算、量化档位（auto/int8/w4a8/nvfp4）、视频解码精度（auto/fp16）、闲置卸载秒数或下载镜像源，可选立即重启引擎生效。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "vramBudget": { "type": "string" },
                    "ramBudget": { "type": "string" },
                    "quantProfile": { "type": "string", "enum": ["auto", "int8", "w4a8", "nvfp4"] },
                    "videoVaePrecision": { "type": "string", "enum": ["auto", "fp16"] },
                    "idleUnloadSeconds": { "type": "integer" },
                    "downloadMirror": { "type": "string", "enum": ["modelscope", "hf-mirror", "huggingface"] },
                    "comfyuiModelsDir": { "type": ["string", "null"] },
                    "platoKey": { "type": ["string", "null"] },
                    "restartEngine": { "type": "boolean", "description": "修改冷参数后是否立即重启引擎，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_engine_control",
            title: "控制 TELA 推理引擎",
            description: "控制本地 TELA 推理引擎：启动（start）、释放显存（free_vram）、热重启（restart）或停止（stop）。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["start", "free_vram", "restart", "stop"] }
                }
            }),
        },
        McpToolSpec {
            name: "tela_cancel_render",
            title: "停止当前正在执行的生成任务",
            description: "取消客户端或 MCP 当前正在推理的视频、静帧或超清放大任务。",
            risk: ToolRisk::Execute,
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolSpec {
            name: "tela_get_task_status",
            title: "查询后台异步 MCP 任务状态",
            description: "查询通过 async=true 提交的后台 MCP 渲染/生图/超清/导出任务进度与结果；省略 taskId 时列出最近异步任务及当前 GPU 占用状态。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "taskId": { "type": "string", "description": "异步任务 ID（mcptask_...），省略则列出最近任务" },
                    "limit": { "type": "integer", "description": "列表上限（1-100），默认 20" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_get_storage_diagnostics",
            title: "查看云端磁盘与缓存诊断",
            description: "查询数据盘总容量/剩余空间、本地模型体积，以及溢写缓存（spill）、临时缓存（cache）、实时预览帧与临时上传文件体积。",
            risk: ToolRisk::Read,
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolSpec {
            name: "tela_cleanup_caches",
            title: "清理临时缓存与溢写文件",
            description: "清理 cache / live_preview / uploads 临时文件；传 stopEngineFirst=true 时可先停止闲置引擎以彻底回收 spill 溢写缓存。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "stopEngineFirst": { "type": "boolean", "description": "是否先停止引擎以一并回收 spill 溢写文件，默认 false" }
                }
            }),
        },
        // --- B. 视觉审片、媒体库与 FFmpeg 工具 ---
        McpToolSpec {
            name: "tela_inspect_media",
            title: "视觉查看图片或抽帧审片",
            description: "读取项目或快速创作目录内的图片（自动缩放为轻量 JPEG 通过 MCP 原生 image 块返回）或视频（用 FFmpeg 均匀抽取 1-4 帧拼图审片），同时返回分辨率与时长元数据。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "required": ["relPath"],
                "properties": {
                    "relPath": { "type": "string", "description": "受控相对路径，例如 projects/<id>/assets/xxx.png 或 outputs/quick/videos/xxx.mp4" },
                    "maxSide": { "type": "integer", "description": "预览图最长边像素（256-1280），默认 960" },
                    "gridFrames": { "type": "integer", "description": "视频审片均匀抽帧数量（1-4，默认 4 帧 2x2 拼图）" },
                    "timeSec": { "type": "number", "description": "可选：仅查看视频指定秒数的单帧" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_list_assets",
            title: "检索全客户端可用媒体资源库",
            description: "跨快速创作、所有导演项目（分镜成片/剧组图视音/工作坊图/截帧/提取音轨）与导出影片聚合检索可复用资产，返回相对路径与来源信息。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaType": { "type": "string", "enum": ["all", "image", "video", "audio"], "description": "按媒介筛选，默认 all" },
                    "search": { "type": "string", "description": "按文件名、提示词或项目名过滤" },
                    "limit": { "type": "integer", "description": "返回数量上限（1-200），默认 40" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_capture_video_frame",
            title: "截取视频帧到项目资产",
            description: "从项目内视频的指定时间点（或首/尾帧）截取一帧 PNG 落盘到项目 assets 目录，可用于下一镜首帧接力。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "videoRelPath"],
                "properties": {
                    "projectId": { "type": "string" },
                    "videoRelPath": { "type": "string", "description": "视频相对路径" },
                    "position": { "type": "string", "enum": ["time", "first", "last"], "description": "截取位置，默认 time" },
                    "timeSec": { "type": "number", "description": "position=time 时的秒数，默认 0" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_extract_audio",
            title: "提取视频音轨到项目资产",
            description: "用 FFmpeg 从项目内视频无损提取 WAV 音轨并计算波形包络，供参考音色或多轨配音使用。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "videoRelPath"],
                "properties": {
                    "projectId": { "type": "string" },
                    "videoRelPath": { "type": "string" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_detect_video_scenes",
            title: "智能检测视频场景切点",
            description: "用 FFmpeg 分析本地视频的镜头切换时间点与分段列表，适合拆镜或参考重拍规划。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "required": ["videoRelPath"],
                "properties": {
                    "videoRelPath": { "type": "string", "description": "视频相对路径" },
                    "threshold": { "type": "number", "description": "切点灵敏度（0.1-0.8），默认 0.32" },
                    "minSceneSec": { "type": "number", "description": "最短镜头秒数，默认 1.5" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_create_refmod",
            title: "制作可复用 RefMod 角色固定卡",
            description: "将 1-6 张角色参考图预编码为本地 RefMod 特征卡（models/refmods/<name>.safetensors），供多项目稳定复用同一角色外貌。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["name", "refRelPaths"],
                "properties": {
                    "name": { "type": "string", "description": "角色卡名称（建议使用字母数字下划线）" },
                    "refRelPaths": { "type": "array", "items": { "type": "string" }, "description": "参考图相对路径数组" },
                    "description": { "type": "string", "description": "可选角色外貌描述" },
                    "async": { "type": "boolean", "description": "设为 true 时立即返回 taskId 在后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_delete_refmod",
            title: "删除本地 RefMod 角色固定卡",
            description: "删除本地 models/refmods/ 中指定的 RefMod 角色卡文件。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "description": "要删除的角色卡名称" }
                }
            }),
        },
        // --- B2. 全客户端统一生成历史 ---
        McpToolSpec {
            name: "tela_history_list",
            title: "查询全客户端生成历史",
            description: "分页查询涵盖快速创作、导演分镜、工作坊、超清放大、成片导出与 MCP 触发的全部图片/视频生成记录，含提交时间、耗时、提示词与核心参数。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "mediaKind": { "type": "string", "enum": ["all", "video", "image"] },
                    "source": { "type": "string", "enum": ["all", "quick_lab", "director", "director_shot", "director_workshop", "director_upscale", "director_export", "mcp"] },
                    "status": { "type": "string", "enum": ["all", "succeeded", "failed", "cancelled"] },
                    "projectId": { "type": "string" },
                    "search": { "type": "string" },
                    "limit": { "type": "integer", "description": "默认 30，最大 200" },
                    "offset": { "type": "integer", "description": "分页偏移量，默认 0" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_history_get",
            title: "查看单条生成历史详情",
            description: "按 recordId 读取单条生成记录的完整提交时间、完成时间、生成耗时、提示词、负向提示词、模型、参考图路径与所有生成参数。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "required": ["recordId"],
                "properties": {
                    "recordId": { "type": "string" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_history_delete",
            title: "删除生成历史记录",
            description: "删除单条生成历史记录；传 deleteFile=true 时可同时清理独立快速创作产物文件（项目分镜受保护）。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["recordId"],
                "properties": {
                    "recordId": { "type": "string" },
                    "deleteFile": { "type": "boolean", "description": "默认 false" }
                }
            }),
        },
        // --- C. 导演台工程与轨道编排 ---
        McpToolSpec {
            name: "tela_director_list_projects",
            title: "列出导演台工程",
            description: "列出本机所有 TELA Studio 导演台工程摘要（ID、名称、画幅、分镜数、已出片数、总时长）。",
            risk: ToolRisk::Read,
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        McpToolSpec {
            name: "tela_director_get_project",
            title: "查看导演台工程详情",
            description: "查看指定工程的完整画布、管线预设、公共资产池（附带 mentionTag <Picture N> 与 @别名）、分镜轨道、Take 版本与多轨音频。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" },
                    "compact": { "type": "boolean", "description": "为 true 时返回精简摘要，节省上下文，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_create_project",
            title: "新建导演台工程",
            description: "新建 TELA Studio 导演台工程，可选传入画幅、全局 commonPrompt 与初始分镜数组（支持直接写 @别名 自动归一化）。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "工程名称" },
                    "template": { "type": "string", "enum": ["comic_r2v", "cinema_fl2v", "vertical_short", "blank"] },
                    "aspectRatio": { "type": "string", "enum": ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "21:9"] },
                    "commonPrompt": { "type": "string", "description": "全局通用影像美学提示词（严禁含角色名/场景名或资产标签）" },
                    "shots": { "type": "array", "items": { "type": "object" }, "description": "可选初始分镜列表" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_update_project",
            title: "更新导演台工程配置",
            description: "更新工程名称、全局 commonPrompt、画布参数（aspectRatio/megapixels/customWidth/customHeight/fps/audioMode）或管线参数（preset/steps/cfg/negativePrompt/sampler/seed/autoRandomSeed/useTurboLora/turboStrength/turboEngine/spectralMode/stepCache/upscaler/latentUpscaler/codecOpsd/windowFrames/windowOverlap/模型覆盖）。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" },
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "commonPrompt": { "type": "string" },
                    "commonEnabled": { "type": "boolean" },
                    "canvas": {
                        "type": "object",
                        "properties": {
                            "aspectRatio": { "type": "string" },
                            "megapixels": { "type": "number" },
                            "customWidth": { "type": "integer" },
                            "customHeight": { "type": "integer" },
                            "fps": { "type": "integer" },
                            "audioMode": { "type": "string", "enum": ["generate", "mute", "source"] }
                        }
                    },
                    "pipeline": {
                        "type": "object",
                        "properties": {
                            "preset": { "type": "string", "enum": ["turbo_draft", "spectral_fast", "standard", "master_vsr"] },
                            "steps": { "type": "integer" },
                            "cfg": { "type": "number" },
                            "negativePrompt": { "type": "string" },
                            "sampler": { "type": "string" },
                            "seed": { "type": "integer" },
                            "autoRandomSeed": { "type": "boolean" },
                            "useTurboLora": { "type": "boolean" },
                            "turboStrength": { "type": "number" },
                            "turboEngine": { "type": "string", "enum": ["auto", "anyflow2", "pih3_4step", "pih3_2step", "fasth3"] },
                            "spectralMode": { "type": "string", "enum": ["off", "on", "speed"] },
                            "stepCache": { "type": "string", "enum": ["off", "liteca", "tea"] },
                            "upscaler": { "type": "string", "enum": ["none", "relayvsr", "relayvsr-x4", "seedvr2", "seedvr2-7b"] },
                            "latentUpscaler": { "type": "string", "enum": ["none", "h3_3d"] },
                            "codecOpsd": { "type": "boolean" },
                            "windowFrames": { "type": "integer" },
                            "windowOverlap": { "type": "integer" },
                            "fl2vaModel": { "type": ["string", "null"] },
                            "ref2vaModel": { "type": ["string", "null"] },
                            "fl2vaTurboLora": { "type": ["string", "null"] },
                            "ref2vaTurboLora": { "type": ["string", "null"] }
                        }
                    },
                    "videoTrackMuted": { "type": "boolean" },
                    "videoTrackVolume": { "type": "number" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_delete_project",
            title: "删除导演台工程",
            description: "删除指定导演台工程及其所有关联素材、成片与缩略图文件。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_duplicate_project",
            title: "复制导演台工程副本",
            description: "完整复制指定导演台工程（含共享资产、分镜与成片文件）作为独立副本。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_manage_assets",
            title: "管理项目共享资产池与源视频",
            description: "管理工程共享资产池（add / rename / remove）及视频重绘/Viggle Remake/无损配音所需的源视频时间轴（set_source_video / clear_source_video）：支持 localPath、mediaUrl（远程流式下载落盘）或 relPath。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "action"],
                "properties": {
                    "projectId": { "type": "string" },
                    "action": { "type": "string", "enum": ["add", "rename", "remove", "set_source_video", "clear_source_video"] },
                    "kind": { "type": "string", "enum": ["image", "video", "audio"], "description": "add/rename/remove 时的资产类型，默认 image" },
                    "localPath": { "type": "string", "description": "导入服务端磁盘绝对路径（也支持直接传 http/https URL）" },
                    "mediaUrl": { "type": "string", "description": "从远程 HTTP/HTTPS URL 流式拉取图片/视频/音频并落盘" },
                    "relPath": { "type": "string", "description": "复用已有项目/快速创作相对路径" },
                    "alias": { "type": "string", "description": "资产别名（如 女主 / 咖啡馆）" },
                    "assetId": { "type": "string", "description": "rename / remove 时定位资产 ID" },
                    "newAlias": { "type": "string", "description": "rename 时的新别名" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_arrange_shots",
            title: "编排分镜轨道",
            description: "对工程分镜轨道执行增删改排：add / update / batch_update（保留已有 Take）/ remove / reorder / replace_all；自动把提示词中的 @别名 归一化为 <Picture N>，支持 Viggle Remake Swap/Edit + 关键帧定锚、ControlNet 结构控制、无损配音 dubMode、源片切片区间、局部蒙版与人脸精修。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "action"],
                "properties": {
                    "projectId": { "type": "string" },
                    "action": { "type": "string", "enum": ["add", "update", "batch_update", "remove", "reorder", "replace_all"] },
                    "shotId": { "type": "string" },
                    "shotIndex": { "type": "integer" },
                    "insertIndex": { "type": "integer" },
                    "shot": shot_patch_schema(),
                    "updates": { "type": "array", "items": { "type": "object" } },
                    "orderShotIds": { "type": "array", "items": { "type": "string" } },
                    "shots": { "type": "array", "items": { "type": "object" } },
                    "compact": { "type": "boolean" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_manage_takes",
            title: "管理分镜成片 Take 版本",
            description: "切换指定分镜当前激活成片（set_active）、收藏/取消星标（toggle_star）或删除指定 Take 及关联视频文件（delete）。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "shotId", "takeId", "action"],
                "properties": {
                    "projectId": { "type": "string" },
                    "shotId": { "type": "string" },
                    "takeId": { "type": "string" },
                    "action": { "type": "string", "enum": ["set_active", "toggle_star", "delete"] }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_manage_audio_tracks",
            title: "编排导演台多轨独立音频",
            description: "管理项目多轨独立音频（音效/旁白/背景音乐）：新增/修改/删除音轨（add_track/update_track/remove_track）及向音轨添加/调整/删除音频片段（add_clip/update_clip/remove_clip）。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "action"],
                "properties": {
                    "projectId": { "type": "string" },
                    "action": { "type": "string", "enum": ["add_track", "update_track", "remove_track", "add_clip", "update_clip", "remove_clip"] },
                    "trackId": { "type": "string" },
                    "clipId": { "type": "string" },
                    "name": { "type": "string" },
                    "role": { "type": "string", "enum": ["sfx", "voice", "bgm"] },
                    "volume": { "type": "number" },
                    "muted": { "type": "boolean" },
                    "solo": { "type": "boolean" },
                    "locked": { "type": "boolean" },
                    "relPath": { "type": "string", "description": "add_clip 时音频相对路径" },
                    "localPath": { "type": "string", "description": "add_clip 时导入服务端磁盘绝对音频路径（也支持 http/https URL）" },
                    "mediaUrl": { "type": "string", "description": "add_clip 时从远程 HTTP/HTTPS URL 流式拉取音频" },
                    "startSec": { "type": "number" },
                    "trimStartSec": { "type": "number" },
                    "durationSec": { "type": "number" },
                    "fadeInSec": { "type": "number" },
                    "fadeOutSec": { "type": "number" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_validate_project",
            title: "零成本静态预检工程",
            description: "不消耗 GPU 对工程执行全链路静态预检：检查空提示词、悬空 <Picture N>、未解析 @别名、文件缺失、全局提示词角色污染、对白语速与 MiniMax H3 17k+5 帧对齐。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" },
                    "shotIds": { "type": "array", "items": { "type": "string" } }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_render_shot",
            title: "渲染导演台分镜",
            description: "调用 TELA 推理引擎渲染指定分镜（或按 shotIds 顺序渲染多镜），自动注册回写 Take 与缩略图；云端推荐传 async=true 配合 tela_get_task_status 轮询防反代 504。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" },
                    "shotId": { "type": "string", "description": "渲染单个分镜 ID" },
                    "shotIds": { "type": "array", "items": { "type": "string" }, "description": "批量渲染多个分镜 ID（与 shotId 二选一，均省略则渲染所有已勾选分镜）" },
                    "freeVramBeforeRun": { "type": "boolean", "description": "渲染前先清理一次显存缓存，默认 false" },
                    "async": { "type": "boolean", "description": "云端防反代 504 推荐：设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_upscale_take",
            title: "对分镜成片执行 2x/4x 超清放大",
            description: "使用 RelayVSR（2x/4x）或 SeedVR2（3B/7B）对指定分镜的成片 Take 执行超清放大，并自动保存为该分镜的最新版本。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "shotId"],
                "properties": {
                    "projectId": { "type": "string" },
                    "shotId": { "type": "string" },
                    "takeId": { "type": "string", "description": "可选：指定 Take ID，省略则取当前激活版本" },
                    "upscaler": { "type": "string", "enum": ["relayvsr", "relayvsr-x4", "seedvr2", "seedvr2-7b"], "description": "默认 relayvsr" },
                    "async": { "type": "boolean", "description": "设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_director_export_movie",
            title: "合并导出完整影片 MP4",
            description: "调用 FFmpeg 将工程所有已渲染分镜与多轨独立音频（音效/旁白/背景音乐）按轨道顺序无缝混音导出为完整 MP4 文件。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["projectId"],
                "properties": {
                    "projectId": { "type": "string" },
                    "scaleMode": { "type": "string", "enum": ["native", "canvas", "1080p", "2x"], "description": "输出分辨率档位，默认 native" },
                    "muteAudio": { "type": "boolean", "description": "是否导出纯无声视频，默认 false" },
                    "outPath": { "type": "string", "description": "可选自定义输出 MP4 绝对路径，省略则保存到 outputs/" },
                    "async": { "type": "boolean", "description": "设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        // --- D. 工作坊静帧与快速创作 ---
        McpToolSpec {
            name: "tela_generate_workshop_image",
            title: "在项目内生成或修图静帧资产",
            description: "使用 TELA 静帧模型（H3-Image 16MP / Ideogram 4.6）为指定项目生成角色/场景/首帧静帧图或修图（支持蒙版重绘与远程参考图 URL）；传 addToSharedAlias 可一步注册为公共资产并返回 <Picture N>。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["projectId", "prompt"],
                "properties": {
                    "projectId": { "type": "string" },
                    "prompt": { "type": "string" },
                    "mode": { "type": "string", "enum": ["generate", "edit"], "description": "默认 generate" },
                    "model": { "type": "string", "description": "可选模型：auto / h3_image / ideogram 或具体权重名，默认 auto" },
                    "width": { "type": "integer", "description": "默认 1024" },
                    "height": { "type": "integer", "description": "默认 1024" },
                    "sourceRelPath": { "type": "string", "description": "修图或参考图时的项目内相对路径" },
                    "refRelPaths": { "type": "array", "items": { "type": "string" }, "description": "多参考图相对路径数组（Ideogram 4.6 多图融合/参考修图，最多 6 张）" },
                    "mediaUrl": { "type": "string", "description": "可选：从远程 HTTP/HTTPS URL 流式拉取源图并用于修图/参考" },
                    "maskRelPath": { "type": "string", "description": "可选：局部重绘黑白蒙版相对路径" },
                    "maskFeather": { "type": "integer", "description": "可选：蒙版羽化像素（0-256）" },
                    "denoise": { "type": "number", "description": "可选：重绘去噪强度（0.05-1.0）" },
                    "snapback": { "type": "boolean", "description": "Ideogram 4.6 修图锁定未改背景" },
                    "seed": { "type": "integer" },
                    "addToSharedAlias": { "type": "string", "description": "可选：生成后自动加入项目共享图片库并命名该别名" },
                    "async": { "type": "boolean", "description": "设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_quick_run_video",
            title: "快速创作单段视频",
            description: "无需创建工程，直接通过 TELA 引擎快速生成 0.5–30 秒带原生立体声的视频并写入生成历史（>15 秒自动滑窗长镜）。支持文生（none）、首尾帧（keyframes）与全能参考（omni）三种互斥模式，以及 FastH3/AnyFlow2/π-H3 加速引擎与潜空间 3D 精修。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["prompt"],
                "properties": {
                    "prompt": { "type": "string" },
                    "aspectRatio": { "type": "string", "enum": ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "4:5", "5:4", "21:9"], "description": "默认 16:9" },
                    "durationSec": { "type": "number", "description": "视频时长（0.5–30 秒，默认 5；超过 15 秒自动启用滑窗长镜）" },
                    "preset": { "type": "string", "enum": ["turbo_draft", "spectral_fast", "standard", "master_vsr"], "description": "默认 turbo_draft" },
                    "audioMode": { "type": "string", "enum": ["generate", "mute"], "description": "默认 generate" },
                    "refMode": { "type": "string", "enum": ["none", "keyframes", "omni"], "description": "参考模式（首尾帧与全能参考互斥）" },
                    "firstFramePath": { "type": "string", "description": "keyframes 模式首帧路径或 URL" },
                    "lastFramePath": { "type": "string", "description": "keyframes 模式尾帧路径或 URL" },
                    "refImagePaths": { "type": "array", "items": { "type": "string" }, "description": "omni 模式参考图片路径或 URL 数组（最多 16 张，<Picture 1..16>）" },
                    "refVideoPaths": { "type": "array", "items": { "type": "string" }, "description": "omni 模式参考视频路径或 URL 数组（最多 16 个，<Video 1..16>）" },
                    "refAudioPaths": { "type": "array", "items": { "type": "string" }, "description": "omni 模式参考音频路径或 URL 数组（最多 16 个，<Audio 1..16>）" },
                    "turboEngine": { "type": "string", "enum": ["auto", "anyflow2", "pih3_4step", "pih3_2step", "fasth3"], "description": "极速加速引擎，默认 auto" },
                    "latentUpscale": { "type": "boolean", "description": "启用潜空间 3D 2x 精修，默认 false" },
                    "codecOpsd": { "type": "boolean", "description": "启用 CodecOPSD 参考视频加速（omni 带参考视频且 ≤15s 生效），默认 false" },
                    "seed": { "type": "integer" },
                    "async": { "type": "boolean", "description": "云端防反代 504 推荐：设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_quick_run_image",
            title: "快速创作静帧生图或修图",
            description: "无需创建工程，直接生成 1K/2K/4K 高清静帧（mode=generate）或参考原图无蒙版精修（mode=edit），自动落盘并记入生成历史。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["prompt"],
                "properties": {
                    "prompt": { "type": "string" },
                    "mode": { "type": "string", "enum": ["generate", "edit"], "description": "默认 generate" },
                    "aspectRatio": { "type": "string", "enum": ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "4:5", "5:4", "21:9"], "description": "默认 16:9" },
                    "megapixels": { "type": "number", "description": "输出像素等级（0.5-16.0：1.0=1K, 2.2=2K, 4.0=4K, H3-Image 支持 8.0/16.0 MP），默认 1.0" },
                    "sourceImagePath": { "type": "string", "description": "mode=edit 时的原图绝对路径、相对路径或 URL" },
                    "refImagePaths": { "type": "array", "items": { "type": "string" }, "description": "多参考图路径或 URL 数组（Ideogram 4.6 多图融合/参考修图，最多 6 张）" },
                    "snapback": { "type": "boolean", "description": "Ideogram 4.6 修图锁定未改背景，默认 true" },
                    "model": { "type": "string", "description": "可选生图模型：auto / h3_image / ideogram 或具体权重名，默认 auto" },
                    "seed": { "type": "integer" },
                    "async": { "type": "boolean", "description": "设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_quick_upscale_video",
            title: "快速超清放大任意视频或图片",
            description: "使用 RelayVSR（2x/4x）、SeedVR2（3B/7B）或 TaoMate-RefVSR（视频提示词引导潜空间超分）对本机、历史或远程 URL 视频/静图执行超清放大，自动保留帧率与音轨并记入生成历史。",
            risk: ToolRisk::Execute,
            input_schema: json!({
                "type": "object",
                "required": ["sourcePath"],
                "properties": {
                    "sourcePath": { "type": "string", "description": "待超清视频或图片的绝对路径、受控相对路径或 URL" },
                    "upscaler": { "type": "string", "enum": ["relayvsr", "relayvsr-x4", "seedvr2", "seedvr2-7b", "taomate_refvsr"], "description": "默认 relayvsr（图片支持 relayvsr/relayvsr-x4/seedvr2/seedvr2-7b；taomate_refvsr 仅视频）" },
                    "scale": { "type": "number", "description": "可选：SeedVR2 目标倍率（1.5 / 2 / 3 / 4），默认 2" },
                    "detail": { "type": "number", "description": "可选：RelayVSR 细节锐化强度（0.0-1.0）" },
                    "interval": { "type": "integer", "description": "可选：RelayVSR 视频关键帧刷新间隔（仅视频）" },
                    "colorFix": { "type": "string", "enum": ["lab", "wavelet", "adain", "off"], "description": "可选：SeedVR2 色彩保真算法" },
                    "noise": { "type": "number", "description": "可选：SeedVR2 纹理细节注入强度（0.0-0.5）" },
                    "tile": { "type": "integer", "description": "可选：SeedVR2 显存分块尺寸（像素，如 512/768/1024）" },
                    "tileOverlap": { "type": "integer", "description": "可选：SeedVR2 分块重叠像素（如 32/64/96）" },
                    "batch": { "type": "integer", "description": "可选：SeedVR2 视频时序批帧数（4k+1，如 5/9/13/17；仅视频）" },
                    "overlap": { "type": "integer", "description": "可选：SeedVR2 视频时序重叠帧数（0-4；仅视频）" },
                    "seed": { "type": "integer", "description": "可选：固定随机种子" },
                    "prompt": { "type": "string", "description": "可选：TaoMate-RefVSR 视频引导超分描述提示词" },
                    "denoise": { "type": "number", "description": "可选：TaoMate-RefVSR 精修重绘幅度（0.15-0.85），默认 0.5" },
                    "steps": { "type": "integer", "enum": [1, 2], "description": "可选：TaoMate-RefVSR 步数（1 或 2），默认 2" },
                    "async": { "type": "boolean", "description": "云端防反代 504 推荐：设为 true 立即返回 taskId 后台执行，默认 false" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_list_quick_outputs",
            title: "查看快速创作历史作品",
            description: "列出快速创作工作坊历史生成的视频、静帧与超清放大作品列表。",
            risk: ToolRisk::Read,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "description": "返回上限（1-100），默认 20" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_quick_delete_output",
            title: "删除快速创作作品与文件",
            description: "删除指定快速创作记录及其关联的本地视频/图片/缩略图文件。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["itemId"],
                "properties": {
                    "itemId": { "type": "string" }
                }
            }),
        },
        McpToolSpec {
            name: "tela_quick_promote_to_project",
            title: "将快速创作作品转为正式导演项目",
            description: "把一条快速创作结果（图片或视频）一键转为正式导演台工程，方便继续多镜续拍、配音与精剪。",
            risk: ToolRisk::Write,
            input_schema: json!({
                "type": "object",
                "required": ["itemId"],
                "properties": {
                    "itemId": { "type": "string" }
                }
            }),
        },
    ]
}

pub fn list_visible_tools_json(mode: McpAccessMode) -> Vec<Value> {
    all_tool_specs()
        .into_iter()
        .filter(|spec| is_tool_allowed(spec.risk, mode))
        .map(|spec| {
            json!({
                "name": spec.name,
                "title": spec.title,
                "description": spec.description,
                "inputSchema": spec.input_schema
            })
        })
        .collect()
}

pub fn count_tools(mode: McpAccessMode) -> (usize, usize) {
    let specs = all_tool_specs();
    let total = specs.len();
    let visible = specs
        .iter()
        .filter(|s| is_tool_allowed(s.risk, mode))
        .count();
    (total, visible)
}

pub async fn dispatch_tool(
    ctx: &McpContext,
    mode: McpAccessMode,
    name: &str,
    args: &Value,
) -> Result<McpToolOutput, String> {
    let spec = all_tool_specs()
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("未知工具: {name}"))?;

    if !is_tool_allowed(spec.risk, mode) {
        return Err(not_allowed_message(name, spec.risk));
    }

    let wants_async = args
        .get("async")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if wants_async && is_long_running_tool(name) {
        let task_id = ctx.tasks.create(name).await;
        let ctx_bg = ctx.clone();
        let tool_name = name.to_string();
        let mut clean_args = args.clone();
        if let Some(obj) = clean_args.as_object_mut() {
            obj.remove("async");
        }
        let tid = task_id.clone();
        tokio::spawn(async move {
            match dispatch_tool_inner(&ctx_bg, &tool_name, &clean_args).await {
                Ok(out) => ctx_bg.tasks.finish_ok(&tid, out.data).await,
                Err(err) => ctx_bg.tasks.finish_err(&tid, err.to_string()).await,
            }
        });
        return Ok(McpToolOutput::json(json!({
            "ok": true,
            "async": true,
            "taskId": task_id,
            "tool": name,
            "status": "running",
            "message": "任务已提交后台异步执行，请调用 tela_get_task_status 轮询状态与结果"
        })));
    }

    dispatch_tool_inner(ctx, name, args)
        .await
        .map_err(|e| e.to_string())
}

async fn dispatch_tool_inner(
    ctx: &McpContext,
    name: &str,
    args: &Value,
) -> AppResult<McpToolOutput> {
    match name {
        "tela_get_system_status" => tool_get_system_status(ctx).await,
        "tela_list_models" => tool_list_models(ctx, args).await,
        "tela_list_model_packs" => tool_list_model_packs(ctx).await,
        "tela_get_config" => tool_get_config(ctx).await,
        "tela_update_config" => tool_update_config(ctx, args).await,
        "tela_engine_control" => tool_engine_control(ctx, args).await,
        "tela_cancel_render" => tool_cancel_render(ctx).await,
        "tela_get_task_status" => tool_get_task_status(ctx, args).await,
        "tela_get_storage_diagnostics" => tool_get_storage_diagnostics(ctx).await,
        "tela_cleanup_caches" => tool_cleanup_caches(ctx, args).await,
        "tela_inspect_media" => tool_inspect_media(ctx, args).await,
        "tela_list_assets" => tool_list_assets(ctx, args).await,
        "tela_capture_video_frame" => tool_capture_video_frame(ctx, args).await,
        "tela_extract_audio" => tool_extract_audio(ctx, args).await,
        "tela_detect_video_scenes" => tool_detect_video_scenes(ctx, args).await,
        "tela_create_refmod" => tool_create_refmod(ctx, args).await,
        "tela_delete_refmod" => tool_delete_refmod(ctx, args).await,
        "tela_history_list" => tool_history_list(ctx, args).await,
        "tela_history_get" => tool_history_get(ctx, args).await,
        "tela_history_delete" => tool_history_delete(ctx, args).await,
        "tela_director_list_projects" => tool_director_list_projects(ctx).await,
        "tela_director_get_project" => tool_director_get_project(ctx, args).await,
        "tela_director_create_project" => tool_director_create_project(ctx, args).await,
        "tela_director_duplicate_project" => tool_director_duplicate_project(ctx, args).await,
        "tela_director_update_project" => tool_director_update_project(ctx, args).await,
        "tela_director_delete_project" => tool_director_delete_project(ctx, args).await,
        "tela_director_manage_assets" => tool_director_manage_assets(ctx, args).await,
        "tela_director_arrange_shots" => tool_director_arrange_shots(ctx, args).await,
        "tela_director_manage_takes" => tool_director_manage_takes(ctx, args).await,
        "tela_director_manage_audio_tracks" => tool_director_manage_audio_tracks(ctx, args).await,
        "tela_director_validate_project" => tool_director_validate_project(ctx, args).await,
        "tela_director_render_shot" => tool_director_render_shot(ctx, args).await,
        "tela_director_upscale_take" => tool_director_upscale_take(ctx, args).await,
        "tela_director_export_movie" => tool_director_export_movie(ctx, args).await,
        "tela_generate_workshop_image" => tool_generate_workshop_image(ctx, args).await,
        "tela_quick_run_video" => tool_quick_run_video(ctx, args).await,
        "tela_quick_run_image" => tool_quick_run_image(ctx, args).await,
        "tela_quick_upscale_video" => tool_quick_upscale_video(ctx, args).await,
        "tela_list_quick_outputs" => tool_list_quick_outputs(ctx, args).await,
        "tela_quick_delete_output" => tool_quick_delete_output(ctx, args).await,
        "tela_quick_promote_to_project" => tool_quick_promote_to_project(ctx, args).await,
        _ => Err(AppError::msg(format!("未实现工具: {name}"))),
    }
}

// ============================================================================
// 辅助函数：@别名归一化、静态预检、工程摘要、FFmpeg 预览编排
// ============================================================================

fn req_str(args: &Value, key: &str) -> AppResult<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| AppError::msg(format!("缺少必填字符串参数: {key}")))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn is_http_url(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    low.starts_with("http://") || low.starts_with("https://")
}

/// 将远程 HTTP/HTTPS 媒体流式下载落盘至 `data/uploads/`（严禁 base64，限 500 MB）
async fn download_remote_media_to_uploads(
    paths: &AppPaths,
    url: &str,
    default_ext: &str,
) -> AppResult<PathBuf> {
    const MAX_BYTES: u64 = 500 * 1024 * 1024;
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .timeout(std::time::Duration::from_secs(180))
        .user_agent("TELA-Studio-MCP/0.1")
        .build()?;

    let resp = client
        .get(url.trim())
        .send()
        .await
        .map_err(|e| AppError::msg(format!("下载远程媒体失败: {e}")))?;
    if !resp.status().is_success() {
        return Err(AppError::msg(format!(
            "下载远程媒体失败: HTTP {}",
            resp.status().as_u16()
        )));
    }
    if let Some(len) = resp.content_length() {
        if len > MAX_BYTES {
            return Err(AppError::msg("远程媒体体积超过 500 MB 上限"));
        }
    }

    let url_path = url.split('?').next().unwrap_or(url);
    let url_ext = Path::new(url_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|e| e.len() <= 6 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    let ct_ext = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|ct| {
            let main = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
            match main.as_str() {
                "image/png" => Some("png"),
                "image/jpeg" | "image/jpg" => Some("jpg"),
                "image/webp" => Some("webp"),
                "video/mp4" => Some("mp4"),
                "video/quicktime" => Some("mov"),
                "video/webm" => Some("webm"),
                "audio/wav" | "audio/x-wav" => Some("wav"),
                "audio/mpeg" => Some("mp3"),
                "audio/flac" => Some("flac"),
                "audio/ogg" => Some("ogg"),
                _ => None,
            }
        })
        .map(str::to_string);
    let ext = url_ext
        .or(ct_ext)
        .unwrap_or_else(|| default_ext.to_string());

    let uploads = paths.uploads_dir();
    tokio::fs::create_dir_all(&uploads).await?;
    let uid = &Uuid::new_v4().simple().to_string()[..12];
    let dest = uploads.join(format!("mcp_{uid}.{ext}"));

    let mut file = tokio::fs::File::create(&dest).await?;
    let mut stream = resp.bytes_stream();
    let mut written: u64 = 0;
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&dest).await;
                return Err(AppError::msg(format!("读取远程媒体流失败: {e}")));
            }
        };
        written += chunk.len() as u64;
        if written > MAX_BYTES {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(AppError::msg("远程媒体体积超过 500 MB 上限"));
        }
        if let Err(e) = file.write_all(&chunk).await {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(AppError::msg(format!("写入临时媒体文件失败: {e}")));
        }
    }
    file.flush().await?;
    Ok(dest)
}

/// 若参数为 `http(s)://` URL，则先流式下载到暂存目录并转为 `outputs/quick/inputs/` 安全相对路径（同时自动回收暂存文件）
async fn resolve_quick_mcp_input(
    paths: &AppPaths,
    raw: Option<String>,
    default_ext: &str,
) -> AppResult<Option<String>> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if is_http_url(&val) {
        let downloaded = download_remote_media_to_uploads(paths, &val, default_ext).await?;
        let staged = quick_lab::stage_quick_input(paths, &downloaded.to_string_lossy())?;
        paths.cleanup_uploaded_temp_file(&downloaded);
        Ok(Some(staged))
    } else {
        Ok(Some(val))
    }
}

async fn resolve_quick_mcp_input_list(
    paths: &AppPaths,
    items: Vec<String>,
    default_ext: &str,
) -> AppResult<Vec<String>> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Some(resolved) = resolve_quick_mcp_input(paths, Some(item), default_ext).await? {
            out.push(resolved);
        }
    }
    Ok(out)
}

fn format_mention_tag(kind: &str, slot_index: usize) -> String {
    let prefix = match kind {
        "video" => "Video",
        "audio" => "Audio",
        _ => "Picture",
    };
    format!("<{prefix} {}>", slot_index + 1)
}

fn next_slot_index(list: &[DirectorAsset]) -> usize {
    list.iter()
        .map(|a| a.slot_index + 1)
        .max()
        .unwrap_or(0)
}

/// 将提示词中的 `@别名` / `@图1` 自动归一化为 `<Picture N>` / `<Video N>` / `<Audio N>`
pub fn normalize_prompt_alias_mentions(
    prompt: &str,
    shared: &DirectorSharedAssets,
    shot: Option<&DirectorShot>,
) -> String {
    if prompt.is_empty() || (!prompt.contains('@') && !prompt.contains('＠')) {
        return prompt.to_string();
    }
    let mut alias_pairs: Vec<(String, String)> = Vec::new();
    let mut add_group = |kind: &str, cn_prefix: &str, en_prefix: &str, items: &[DirectorAsset]| {
        for a in items {
            if a.rel_path.trim().is_empty() {
                continue;
            }
            let tag = format_mention_tag(kind, a.slot_index);
            let alias = a.alias.trim();
            if !alias.is_empty() {
                alias_pairs.push((alias.to_string(), tag.clone()));
            }
            alias_pairs.push((format!("{cn_prefix}{}", a.slot_index + 1), tag.clone()));
            alias_pairs.push((format!("{en_prefix}{}", a.slot_index + 1), tag.clone()));
        }
    };

    add_group("image", "图", "Picture", &shared.images);
    add_group("video", "视频", "Video", &shared.videos);
    add_group("audio", "音频", "Audio", &shared.audios);
    if let Some(s) = shot {
        add_group("image", "图", "Picture", &s.refs);
        add_group("video", "视频", "Video", &s.ref_videos);
        add_group("audio", "音频", "Audio", &s.ref_audios);
    }

    if alias_pairs.is_empty() {
        return prompt.to_string();
    }
    // 按别名长度降序排序，避免短别名抢匹配长别名前缀
    alias_pairs.sort_by(|a, b| b.0.chars().count().cmp(&a.0.chars().count()));

    let mut lower_map: BTreeMap<String, String> = BTreeMap::new();
    let mut escaped_parts = Vec::new();
    for (k, v) in alias_pairs {
        let low = k.to_lowercase();
        if !lower_map.contains_key(&low) {
            lower_map.insert(low, v);
            escaped_parts.push(regex::escape(&k));
        }
    }

    // Rust regex 不支持 lookbehind，通过前置边界捕获组保留前导字符
    let pattern = format!(r"(?i)(^|[^A-Za-z0-9._%+-])[@＠]({})", escaped_parts.join("|"));
    let Ok(re) = Regex::new(&pattern) else {
        return prompt.to_string();
    };
    re.replace_all(prompt, |caps: &regex::Captures| {
        let prefix = &caps[1];
        let key = caps[2].to_lowercase();
        match lower_map.get(&key) {
            Some(tag) => format!("{prefix}{tag}"),
            None => caps[0].to_string(),
        }
    })
    .to_string()
}

fn apply_shot_patch(shot: &mut DirectorShot, patch: &Value, shared: &DirectorSharedAssets) {
    if let Some(title) = patch.get("title").and_then(|v| v.as_str()) {
        let t = title.trim();
        if !t.is_empty() {
            shot.title = t.chars().take(80).collect();
        }
    }
    if let Some(dur) = patch.get("durationSec").and_then(|v| v.as_f64()) {
        shot.duration_sec =
            ((dur.clamp(0.5, MAX_SHOT_DURATION_SEC)) * 100.0).round() / 100.0;
    }
    if let Some(mode) = patch.get("mode").and_then(|v| v.as_str()) {
        let m = mode.trim().to_ascii_lowercase();
        if matches!(m.as_str(), "t2v" | "i2v" | "fl2v" | "r2v" | "v2v" | "rv2v") {
            shot.mode = m;
        }
    }
    if let Some(sf) = patch.get("startFrame") {
        if sf.is_null() {
            shot.start_frame = None;
        } else if let Some(rel) = sf
            .as_str()
            .or_else(|| sf.get("relPath").and_then(|v| v.as_str()))
        {
            let r = rel.trim();
            if !r.is_empty() {
                shot.start_frame = Some(DirectorMediaRef {
                    rel_path: r.to_string(),
                    original_name: sf
                        .get("originalName")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    width: None,
                    height: None,
                    duration_sec: None,
                });
            }
        }
    }
    if let Some(ef) = patch.get("endFrame") {
        if ef.is_null() {
            shot.end_frame = None;
        } else if let Some(rel) = ef
            .as_str()
            .or_else(|| ef.get("relPath").and_then(|v| v.as_str()))
        {
            let r = rel.trim();
            if !r.is_empty() {
                shot.end_frame = Some(DirectorMediaRef {
                    rel_path: r.to_string(),
                    original_name: ef
                        .get("originalName")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    width: None,
                    height: None,
                    duration_sec: None,
                });
            }
        }
    }
    if let Some(prompt) = patch.get("prompt").and_then(|v| v.as_str()) {
        shot.prompt = normalize_prompt_alias_mentions(prompt, shared, Some(shot));
        // 若未显式传 mode 且新提示词引用了 <Picture/Video/Audio N>，自动切为 r2v
        if patch.get("mode").is_none()
            && shot.start_frame.is_none()
            && shot.end_frame.is_none()
            && Regex::new(r"(?i)<(Picture|Video|Audio)\s+\d+\s*>")
                .map(|r| r.is_match(&shot.prompt))
                .unwrap_or(false)
        {
            shot.mode = "r2v".to_string();
        }
    }
    if let Some(c) = patch.get("continuityFromPrev").and_then(|v| v.as_bool()) {
        shot.continuity_from_prev = c;
    }
    if let Some(ov) = patch.get("continuityOverlap").and_then(|v| v.as_u64()) {
        shot.continuity_overlap = (ov as u32).clamp(5, 60);
    }
    if let Some(cr) = patch.get("continuityRedraw").and_then(|v| v.as_f64()) {
        shot.continuity_redraw = cr.clamp(0.0, 0.5);
    }
    if let Some(am) = patch.get("audioMode").and_then(|v| v.as_str()) {
        if matches!(am, "generate" | "mute" | "source") {
            shot.audio_mode = am.to_string();
            shot.audio_override = true;
        }
    }
    if let Some(ao) = patch.get("audioOverride").and_then(|v| v.as_bool()) {
        shot.audio_override = ao;
    }
    if let Some(sel) = patch.get("selectedForRun").and_then(|v| v.as_bool()) {
        shot.selected_for_run = sel;
    }
    if let Some(ss) = patch.get("sourceStartSec") {
        shot.source_start_sec = ss.as_f64().map(|v| v.max(0.0));
    }
    if let Some(se) = patch.get("sourceEndSec") {
        shot.source_end_sec = se.as_f64().map(|v| v.max(0.0));
    }
    if let Some(dm) = patch.get("dubMode").and_then(|v| v.as_bool()) {
        shot.dub_mode = dm;
        if dm {
            shot.remake_enabled = false;
        }
    }
    if let Some(re) = patch.get("remakeEnabled").and_then(|v| v.as_bool()) {
        shot.remake_enabled = re;
        if re {
            shot.dub_mode = false;
        }
    }
    if let Some(rm) = patch.get("remakeMode").and_then(|v| v.as_str()) {
        if matches!(rm, "swap" | "edit") {
            shot.remake_mode = rm.to_string();
        }
    }
    if let Some(pins) = patch.get("remakePins").and_then(|v| v.as_array()) {
        shot.remake_pins = pins
            .iter()
            .filter_map(|p| {
                let rel_path = p.get("relPath")?.as_str()?.trim().to_string();
                if rel_path.is_empty() {
                    return None;
                }
                let frame = p
                    .get("frame")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    .min(736) as u32;
                let id = p
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        format!("pin_{}", &Uuid::new_v4().simple().to_string()[..8])
                    });
                Some(DirectorRemakePin {
                    id,
                    rel_path,
                    frame,
                })
            })
            .collect();
    }
    if let Some(ctrl) = patch.get("controlRelPath") {
        shot.control_rel_path = ctrl
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(cs) = patch.get("controlStrength").and_then(|v| v.as_f64()) {
        shot.control_strength = cs.clamp(0.05, 2.0);
    }
    if let Some(cst) = patch.get("controlStart").and_then(|v| v.as_f64()) {
        shot.control_start = cst.clamp(0.0, 1.0);
        if shot.control_end < shot.control_start {
            shot.control_end = shot.control_start;
        }
    }
    if let Some(ced) = patch.get("controlEnd").and_then(|v| v.as_f64()) {
        shot.control_end = ced.clamp(shot.control_start, 1.0);
    }
    if let Some(mask) = patch.get("maskRelPath") {
        shot.mask_rel_path = mask
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(mf) = patch.get("maskFeather").and_then(|v| v.as_u64()) {
        shot.mask_feather = (mf as u32).min(256);
    }
    if let Some(mg) = patch.get("maskGrow").and_then(|v| v.as_u64()) {
        shot.mask_grow = (mg as u32).min(128);
    }
    if let Some(md) = patch.get("maskDenoise").and_then(|v| v.as_f64()) {
        shot.mask_denoise = md.clamp(0.05, 1.0);
    }
    if let Some(ff) = patch.get("facefix").and_then(|v| v.as_bool()) {
        shot.facefix = ff;
    }
    if let Some(rm) = patch.get("refmodId") {
        shot.refmod_id = rm
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(rs) = patch.get("refmodStrength").and_then(|v| v.as_f64()) {
        shot.refmod_strength = rs.clamp(0.0, 1.0);
    }
    if let Some(ris) = patch.get("refImageSize").and_then(|v| v.as_str()) {
        let norm = ris.trim().to_ascii_lowercase();
        if matches!(norm.as_str(), "match" | "1024" | "1280" | "1536" | "max") {
            shot.ref_image_size = norm;
        }
    }
    if let Some(loras) = patch.get("loras").and_then(|v| v.as_array()) {
        shot.loras = loras
            .iter()
            .filter_map(|l| {
                let name = l.get("name")?.as_str()?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                Some(DirectorShotLora {
                    name,
                    strength: l
                        .get("strength")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0)
                        .clamp(-2.0, 2.0),
                    mode: l
                        .get("mode")
                        .and_then(|v| v.as_str())
                        .unwrap_or("fold")
                        .to_string(),
                    active: l.get("active").and_then(|v| v.as_bool()).unwrap_or(true),
                })
            })
            .collect();
    }
}

pub fn build_project_diagnostics(
    paths: &AppPaths,
    proj: &DirectorProject,
    filter_shot_ids: Option<&[String]>,
    check_files: bool,
    quant_profile: Option<&str>,
) -> Value {
    let fps = proj.canvas.fps.max(1);
    let tag_re = Regex::new(r"(?i)<(Picture|Video|Audio)\s+(\d+)\s*>").unwrap();
    let at_re = Regex::new(r"(^|[^A-Za-z0-9._%+-])[@＠]([A-Za-z0-9_\u4e00-\u9fff-]{1,24})").unwrap();
    let d_re = Regex::new(r"(?i)<d>(?:\s*\[[^\]]+\]\s*)?([^<]+)</d>").unwrap();

    let shared_img_slots: BTreeSet<usize> = proj.shared.images.iter().map(|a| a.slot_index).collect();
    let shared_vid_slots: BTreeSet<usize> = proj.shared.videos.iter().map(|a| a.slot_index).collect();
    let shared_aud_slots: BTreeSet<usize> = proj.shared.audios.iter().map(|a| a.slot_index).collect();

    let mut shot_reports = Vec::new();
    let mut error_count = 0usize;
    let mut warning_count = 0usize;
    let mut total_frames = 0u32;

    for (idx, shot) in proj.shots.iter().enumerate() {
        if let Some(ids) = filter_shot_ids {
            if !ids.is_empty() && !ids.iter().any(|x| x == &shot.id) {
                continue;
            }
        }
        let aligned_frames = snap_minimax_frames(shot.duration_sec, fps);
        let actual_dur = ((aligned_frames as f64 / fps as f64) * 100.0).round() / 100.0;
        total_frames += aligned_frames;

        let mut errors: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();

        if shot.prompt.trim().is_empty()
            && proj.shared.common_prompt.trim().is_empty()
            && !shot.dub_mode
        {
            errors.push("提示词为空，无法渲染".to_string());
        }

        let local_img_slots: BTreeSet<usize> = shot.refs.iter().map(|a| a.slot_index).collect();
        let local_vid_slots: BTreeSet<usize> = shot.ref_videos.iter().map(|a| a.slot_index).collect();
        let local_aud_slots: BTreeSet<usize> = shot.ref_audios.iter().map(|a| a.slot_index).collect();

        let mut used_img_slots = BTreeSet::new();
        for cap in tag_re.captures_iter(&shot.prompt) {
            let kind = cap[1].to_ascii_lowercase();
            let num: usize = cap[2].parse().unwrap_or(0);
            if num == 0 {
                continue;
            }
            let slot_idx = num - 1;
            match kind.as_str() {
                "picture" => {
                    used_img_slots.insert(slot_idx);
                    if !shared_img_slots.contains(&slot_idx) && !local_img_slots.contains(&slot_idx) {
                        warnings.push(format!("提示词引用了 <Picture {num}>，但该槽位不存在对应图片"));
                    }
                }
                "video" => {
                    if !shared_vid_slots.contains(&slot_idx) && !local_vid_slots.contains(&slot_idx) {
                        warnings.push(format!("提示词引用了 <Video {num}>，但该槽位不存在对应视频"));
                    }
                }
                "audio" => {
                    if !shared_aud_slots.contains(&slot_idx) && !local_aud_slots.contains(&slot_idx) {
                        warnings.push(format!("提示词引用了 <Audio {num}>，但该槽位不存在对应音频"));
                    }
                }
                _ => {}
            }
        }

        let mut unresolved_ats = Vec::new();
        for cap in at_re.captures_iter(&shot.prompt) {
            let tok = format!("@{}", &cap[2]);
            if !unresolved_ats.contains(&tok) {
                unresolved_ats.push(tok);
            }
        }
        if !unresolved_ats.is_empty() {
            warnings.push(format!(
                "提示词中仍有未匹配到资产别名的 @ 引用: {}",
                unresolved_ats.join(", ")
            ));
        }

        if check_files {
            if let Some(sf) = &shot.start_frame {
                if !paths
                    .resolve_safe_rel_path(&sf.rel_path)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
                {
                    errors.push(format!("首帧文件不存在: {}", sf.rel_path));
                }
            }
            if let Some(ef) = &shot.end_frame {
                if !paths
                    .resolve_safe_rel_path(&ef.rel_path)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
                {
                    errors.push(format!("尾帧文件不存在: {}", ef.rel_path));
                }
            }
            for a in proj.shared.images.iter().filter(|a| used_img_slots.contains(&a.slot_index)) {
                if !paths
                    .resolve_safe_rel_path(&a.rel_path)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
                {
                    errors.push(format!("引用图片「{}」磁盘文件缺失: {}", a.alias, a.rel_path));
                }
            }
            if let Some(ctrl) = shot
                .control_rel_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !paths
                    .resolve_safe_rel_path(ctrl)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
                {
                    errors.push(format!("ControlNet 控制素材不存在: {ctrl}"));
                }
            }
            if let Some(mask) = shot
                .mask_rel_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !paths
                    .resolve_safe_rel_path(mask)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
                {
                    errors.push(format!("局部重绘蒙版文件不存在: {mask}"));
                }
            }
            for pin in &shot.remake_pins {
                if !paths
                    .resolve_safe_rel_path(&pin.rel_path)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
                {
                    errors.push(format!("Viggle Remake 定锚图不存在: {}", pin.rel_path));
                }
            }
        }

        // 检查新增高级模型与互斥约束（ControlNet / Viggle Remake / Dub / Latent 3D / Extend）
        let has_control = shot
            .control_rel_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some();
        let has_mask = shot
            .mask_rel_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some();
        let has_source_or_ref_video = !proj.source_timeline.clips.is_empty()
            || !proj.shared.videos.is_empty()
            || !shot.ref_videos.is_empty();
        let eff_audio = if shot.audio_override {
            shot.audio_mode.as_str()
        } else {
            proj.canvas.audio_mode.as_str()
        };

        if shot.dub_mode && shot.remake_enabled {
            errors.push("无损配音 (dubMode) 与 Viggle Remake (remakeEnabled) 互斥，不能同时开启".to_string());
        }
        if has_control {
            if aligned_frames > AUTO_WINDOW_TRIGGER_FRAMES || proj.pipeline.window_frames > 0 {
                errors.push("ControlNet 结构控制暂不支持超过 15 秒或开启滑窗的长镜".to_string());
            }
            if shot.dub_mode || has_mask {
                errors.push("ControlNet 结构控制暂不支持与无损配音或局部蒙版同时开启".to_string());
            }
            if matches!(quant_profile, Some("w4a8") | Some("nvfp4")) {
                errors.push("ControlNet 结构控制仅支持 INT8 / BF16，当前量化档位为 4-bit".to_string());
            }
        }
        if shot.remake_enabled {
            if !has_source_or_ref_video {
                errors.push("Viggle Remake 需要先通过 set_source_video 导入源视频或提供参考视频".to_string());
            }
            let is_edit = shot.remake_mode.eq_ignore_ascii_case("edit");
            let has_any_img_or_refmod = !used_img_slots.is_empty()
                || !shot.remake_pins.is_empty()
                || shot
                    .refmod_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_some();
            if !is_edit && !has_any_img_or_refmod {
                warnings.push("Viggle Remake Swap 模式建议在提示词中引用角色图、添加定锚图 (remakePins) 或指定 refmodId".to_string());
            }
        }
        if shot.dub_mode {
            if !has_source_or_ref_video {
                errors.push("无损配音 (dubMode) 需要先通过 set_source_video 导入源视频".to_string());
            }
            if eff_audio == "mute" || eff_audio == "source" {
                warnings.push("无损配音模式将自动强制切换为 AI 配音 (--audio generate)".to_string());
            }
            if proj.pipeline.upscaler != "none" || proj.pipeline.latent_upscaler != "none" || has_mask {
                warnings.push("无损配音模式将自动跳过超分与局部蒙版以符合引擎约束".to_string());
            }
        }
        if proj.pipeline.latent_upscaler == "h3_3d" {
            if proj.pipeline.upscaler != "none" {
                warnings.push("潜空间 3D 超分不能与像素超分 (RelayVSR/SeedVR2) 同时生效，渲染时将优先像素超分并跳过潜空间超分".to_string());
            } else if shot.remake_enabled || (has_mask && shot.facefix) || shot.continuity_from_prev {
                warnings.push("潜空间 3D 超分不兼容 Remake / 人脸精修 / 顺延续拍，该镜将自动跳过潜空间超分".to_string());
            } else if has_control {
                warnings.push("ControlNet 模式下潜空间 3D 超分将自动使用纯放大 (:x2) 模式以兼容引擎".to_string());
            }
        }
        if shot.continuity_from_prev && eff_audio == "source" {
            warnings.push("顺延续拍 (--extend) 不兼容保留原声 (--audio forced)，渲染时将自动切换为 AI 配音".to_string());
        }

        // 检查全局 commonPrompt 角色名泄漏
        let common_text = proj.shared.common_prompt.trim();
        if proj.shared.common_enabled && !common_text.is_empty() && shot.mode == "r2v" {
            let leaked: Vec<&str> = proj
                .shared
                .images
                .iter()
                .filter(|a| {
                    let al = a.alias.trim();
                    al.chars().count() >= 2
                        && common_text.contains(al)
                        && !used_img_slots.contains(&a.slot_index)
                })
                .map(|a| a.alias.as_str())
                .collect();
            if !leaked.is_empty() {
                warnings.push(format!(
                    "全局 commonPrompt 包含未在本镜出场的资产名（{}），可能凭空召唤无关角色",
                    leaked.join("、")
                ));
            }
        }

        // 检查 <d> 中文对白语速
        let spoken_chars: usize = d_re
            .captures_iter(&shot.prompt)
            .map(|c| {
                c[1].chars()
                    .filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch))
                    .count()
            })
            .sum();
        let max_comfort = ((actual_dur * 7.5).round() as usize).max(12);
        if spoken_chars > max_comfort {
            warnings.push(format!(
                "本镜对白约 {spoken_chars} 字，在 {actual_dur:.1}s 内语速偏快（建议 ≤ {} 字）",
                (actual_dur * 5.5).round() as usize
            ));
        }

        error_count += errors.len();
        warning_count += warnings.len();

        shot_reports.push(json!({
            "shotNumber": idx + 1,
            "id": shot.id,
            "title": shot.title,
            "mode": shot.mode,
            "durationSec": shot.duration_sec,
            "alignedFrames": aligned_frames,
            "actualDurationSec": actual_dur,
            "continuityFromPrev": shot.continuity_from_prev,
            "valid": errors.is_empty(),
            "errors": errors,
            "warnings": warnings,
        }));
    }

    json!({
        "ok": error_count == 0,
        "errorCount": error_count,
        "warningCount": warning_count,
        "totalAlignedFrames": total_frames,
        "totalActualDurationSec": ((total_frames as f64 / fps as f64) * 100.0).round() / 100.0,
        "shots": shot_reports
    })
}

fn enrich_assets_json(kind: &str, items: &[DirectorAsset]) -> Vec<Value> {
    items
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "kind": a.kind,
                "slotIndex": a.slot_index,
                "alias": a.alias,
                "mentionTag": format_mention_tag(kind, a.slot_index),
                "aliasTag": format!("@{}", a.alias),
                "relPath": a.rel_path,
                "originalName": a.original_name,
            })
        })
        .collect()
}

pub fn summarize_project_for_agent(
    paths: &AppPaths,
    proj: &DirectorProject,
    compact: bool,
    include_diag: bool,
) -> Value {
    let fps = proj.canvas.fps.max(1);
    let mut t_cursor = 0.0f64;
    let mut total_frames = 0u32;
    let mut shots_out = Vec::new();

    for (idx, s) in proj.shots.iter().enumerate() {
        let dur = s.duration_sec.max(0.5);
        let aligned_frames = snap_minimax_frames(dur, fps);
        let actual_dur = ((aligned_frames as f64 / fps as f64) * 100.0).round() / 100.0;
        total_frames += aligned_frames;

        let active_take = s
            .active_take_id
            .as_deref()
            .and_then(|aid| s.takes.iter().find(|t| t.id == aid))
            .or_else(|| s.takes.first());

        if compact {
            shots_out.push(json!({
                "shotNumber": idx + 1,
                "id": s.id,
                "title": s.title,
                "mode": s.mode,
                "startSec": (t_cursor * 100.0).round() / 100.0,
                "endSec": ((t_cursor + dur) * 100.0).round() / 100.0,
                "durationSec": dur,
                "alignedFrames": aligned_frames,
                "continuityFromPrev": s.continuity_from_prev,
                "remakeEnabled": s.remake_enabled,
                "dubMode": s.dub_mode,
                "hasControlnet": s.control_rel_path.as_deref().map(|v| !v.trim().is_empty()).unwrap_or(false),
                "selectedForRun": s.selected_for_run,
                "rendered": active_take.is_some(),
                "takeCount": s.takes.len(),
                "activeTakeRelPath": active_take.map(|t| t.rel_path.clone()),
            }));
        } else {
            shots_out.push(json!({
                "index": idx,
                "shotNumber": idx + 1,
                "id": s.id,
                "title": s.title,
                "mode": s.mode,
                "startSec": (t_cursor * 100.0).round() / 100.0,
                "endSec": ((t_cursor + dur) * 100.0).round() / 100.0,
                "durationSec": dur,
                "alignedFrames": aligned_frames,
                "actualDurationSec": actual_dur,
                "prompt": s.prompt,
                "startFrame": s.start_frame,
                "endFrame": s.end_frame,
                "refs": enrich_assets_json("image", &s.refs),
                "refVideos": enrich_assets_json("video", &s.ref_videos),
                "refAudios": enrich_assets_json("audio", &s.ref_audios),
                "sourceStartSec": s.source_start_sec,
                "sourceEndSec": s.source_end_sec,
                "remakeEnabled": s.remake_enabled,
                "remakeMode": s.remake_mode,
                "remakePins": s.remake_pins,
                "controlRelPath": s.control_rel_path,
                "controlStrength": s.control_strength,
                "controlStart": s.control_start,
                "controlEnd": s.control_end,
                "continuityFromPrev": s.continuity_from_prev,
                "continuityOverlap": s.continuity_overlap,
                "continuityRedraw": s.continuity_redraw,
                "dubMode": s.dub_mode,
                "maskRelPath": s.mask_rel_path,
                "maskFeather": s.mask_feather,
                "maskGrow": s.mask_grow,
                "maskDenoise": s.mask_denoise,
                "facefix": s.facefix,
                "refmodId": s.refmod_id,
                "refmodStrength": s.refmod_strength,
                "refImageSize": s.ref_image_size,
                "loras": s.loras,
                "audioOverride": s.audio_override,
                "audioMode": if s.audio_override { &s.audio_mode } else { &proj.canvas.audio_mode },
                "selectedForRun": s.selected_for_run,
                "rendered": active_take.is_some(),
                "takeCount": s.takes.len(),
                "activeTake": active_take,
            }));
        }
        t_cursor += dur;
    }

    let shared_json = json!({
        "commonEnabled": proj.shared.common_enabled,
        "commonPrompt": proj.shared.common_prompt,
        "images": enrich_assets_json("image", &proj.shared.images),
        "videos": enrich_assets_json("video", &proj.shared.videos),
        "audios": enrich_assets_json("audio", &proj.shared.audios),
    });

    let mut out = if compact {
        json!({
            "id": proj.id,
            "title": proj.title,
            "aspectRatio": proj.canvas.aspect_ratio,
            "fps": fps,
            "preset": proj.pipeline.preset,
            "shared": shared_json,
            "sourceClipCount": proj.source_timeline.clips.len(),
            "totalDurationSec": (t_cursor * 100.0).round() / 100.0,
            "totalAlignedFrames": total_frames,
            "shotCount": shots_out.len(),
            "audioTrackCount": proj.audio_tracks.len(),
            "shots": shots_out,
        })
    } else {
        json!({
            "id": proj.id,
            "title": proj.title,
            "description": proj.description,
            "canvas": proj.canvas,
            "pipeline": proj.pipeline,
            "shared": shared_json,
            "sourceTimeline": proj.source_timeline,
            "videoTrackMuted": proj.video_track_muted,
            "videoTrackVolume": proj.video_track_volume,
            "audioTracks": proj.audio_tracks,
            "totalDurationSec": (t_cursor * 100.0).round() / 100.0,
            "totalAlignedFrames": total_frames,
            "shotCount": shots_out.len(),
            "shots": shots_out,
        })
    };

    if include_diag {
        let diag = build_project_diagnostics(paths, proj, None, false, None);
        out.as_object_mut()
            .unwrap()
            .insert("diagnostics".to_string(), diag);
    }
    out
}

// ============================================================================
// 具体工具实现
// ============================================================================

async fn tool_get_system_status(ctx: &McpContext) -> AppResult<McpToolOutput> {
    let cfg = ctx.config.read().await.clone();
    let doc = doctor::run_doctor(&ctx.paths, &cfg).await?;
    let engine = ctx.supervisor.status().await;
    let projects = store::list_projects(&ctx.paths).unwrap_or_default();
    let quick_count = quick_lab::list_history(&ctx.paths).map(|v| v.len()).unwrap_or(0);

    Ok(McpToolOutput::json(json!({
        "portable": ctx.paths.portable,
        "telaVersion": doc.tela_version,
        "ready": doc.ok,
        "gpu": {
            "name": doc.gpu_name,
            "supported": doc.gpu_supported,
            "vramTotalMb": doc.vram_total_mb,
            "vramFreeMb": if engine.running && engine.vram_total_mb > 0 { engine.vram_free_mb } else { doc.vram_free_mb },
        },
        "host": {
            "ramTotalMb": doc.ram_total_mb,
            "ramAvailMb": doc.ram_avail_mb,
        },
        "engine": {
            "running": engine.running,
            "ready": engine.ready,
            "vramLoaded": engine.vram_loaded,
            "activeJobs": engine.active_jobs,
            "queuedJobs": engine.queued_jobs,
            "gpuBusy": ctx.render_ctrl.is_busy(),
            "currentTask": ctx.render_ctrl.current_label().await,
            "runningAsyncTasks": ctx.tasks.running_count().await,
            "defaultModel": engine.default_model,
            "lastError": engine.last_error,
        },
        "models": {
            "videoReady": doc.inventory.video_ready,
            "hasRef2va": doc.inventory.has_ref2va,
            "hasFl2va": doc.inventory.has_fl2va,
            "hasFasth3": doc.inventory.has_fasth3,
            "hasH3Image": doc.inventory.has_h3_image,
            "hasIdeogram": doc.inventory.has_ideogram,
            "hasViggleRemake": doc.inventory.has_viggle_remake,
            "hasViggleRemakeSwap": doc.inventory.has_viggle_remake_swap,
            "hasViggleRemakeEdit": doc.inventory.has_viggle_remake_edit,
            "hasControlnet": doc.inventory.has_controlnet,
            "hasPih3": doc.inventory.has_pih3,
            "hasPih34step": doc.inventory.has_pih3_4step,
            "hasPih32step": doc.inventory.has_pih3_2step,
            "hasAnyflow2": doc.inventory.has_anyflow2,
            "hasCodecopsd": doc.inventory.has_codecopsd,
            "hasLatentUpscaler3d": doc.inventory.has_latent_upscaler_3d,
            "hasTaomateRefvsr": doc.inventory.has_taomate_refvsr,
            "hasVideoVaeFp16": doc.inventory.has_video_vae_fp16,
            "hasRelayvsr": doc.inventory.has_relayvsr,
            "hasRelayvsrX4": doc.inventory.has_relayvsr_x4,
            "hasSeedvr2": doc.inventory.has_seedvr2,
            "hasSeedvr23b": doc.inventory.has_seedvr2_3b,
            "hasSeedvr27b": doc.inventory.has_seedvr2_7b,
            "missingForVideo": doc.inventory.missing_for_video,
        },
        "projectCount": projects.len(),
        "quickOutputCount": quick_count,
    })))
}

async fn tool_list_models(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let cfg = ctx.config.read().await.clone();
    let inv = doctor::scan_model_inventory(&ctx.paths, &cfg);
    let cat = opt_str(args, "category").unwrap_or_else(|| "all".to_string());
    let data = match cat.as_str() {
        "diffusion" => json!({ "diffusionModels": inv.diffusion_models }),
        "lora" => json!({ "loras": inv.loras }),
        "upscaler" => json!({ "upscalers": inv.upscalers }),
        "model_patches" => json!({ "modelPatches": inv.model_patches }),
        "refmod" => json!({ "refmods": inv.refmods }),
        "vae" => json!({ "vaes": inv.vaes }),
        "text_encoder" => json!({ "textEncoders": inv.text_encoders }),
        _ => serde_json::to_value(&inv)?,
    };
    Ok(McpToolOutput::json(data))
}

async fn tool_get_task_status(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let engine = ctx.supervisor.status().await;
    let gpu_busy = ctx.render_ctrl.is_busy();
    let current_task = ctx.render_ctrl.current_label().await;
    if let Some(tid) = opt_str(args, "taskId") {
        let rec = ctx
            .tasks
            .get(&tid)
            .await
            .ok_or_else(|| AppError::msg(format!("未找到异步任务: {tid}")))?;
        return Ok(McpToolOutput::json(json!({
            "task": rec,
            "engine": {
                "running": engine.running,
                "activeJobs": engine.active_jobs,
                "queuedJobs": engine.queued_jobs,
                "gpuBusy": gpu_busy,
                "currentTask": current_task,
            }
        })));
    }
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;
    let tasks = ctx.tasks.list(limit).await;
    let running_count = ctx.tasks.running_count().await;
    Ok(McpToolOutput::json(json!({
        "count": tasks.len(),
        "runningCount": running_count,
        "gpuBusy": gpu_busy,
        "currentTask": current_task,
        "tasks": tasks,
    })))
}

async fn tool_get_storage_diagnostics(ctx: &McpContext) -> AppResult<McpToolOutput> {
    let cfg = ctx.config.read().await.clone();
    let diag = compute_storage_diagnostics(&ctx.paths, &cfg);
    Ok(McpToolOutput::json(serde_json::to_value(diag)?))
}

async fn tool_cleanup_caches(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let stop_first = args
        .get("stopEngineFirst")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let res = cleanup_temp_caches_impl(&ctx.paths, &ctx.supervisor, stop_first).await;
    Ok(McpToolOutput::json(serde_json::to_value(res)?))
}

async fn tool_engine_control(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let action = req_str(args, "action")?;
    let cfg = ctx.config.read().await.clone();
    match action.as_str() {
        "start" => {
            ctx.supervisor.ensure_started(&cfg).await?;
        }
        "restart" => {
            ctx.supervisor.restart(&cfg).await?;
        }
        "stop" => {
            ctx.supervisor.stop().await;
        }
        "free_vram" => {
            let _ = ctx.supervisor.free_vram().await?;
        }
        other => return Err(AppError::msg(format!("不支持的引擎动作: {other}"))),
    }
    let st = ctx.supervisor.status().await;
    Ok(McpToolOutput::json(json!({ "ok": true, "action": action, "engine": st })))
}

/// 用 FFmpeg 实时生成轻量 JPEG 预览图（单图缩放或视频 2x2 拼图），仅在内存中编码传输给 AI，不持久化任何 base64
async fn tool_inspect_media(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let rel = req_str(args, "relPath")?;
    let abs = ctx.paths.resolve_safe_rel_path(&rel)?;
    if !abs.is_file() {
        return Err(AppError::msg(format!("媒体文件不存在: {rel}")));
    }

    let max_side = args
        .get("maxSide")
        .and_then(|v| v.as_u64())
        .unwrap_or(960)
        .clamp(256, 1280) as u32;
    let ext = abs
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_video = matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv" | "avi");
    let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp");
    if !is_video && !is_image {
        return Err(AppError::msg(format!("暂不支持视觉查看该文件类型: .{ext}")));
    }

    let probed = ffmpeg::probe_video(&ctx.paths, &abs).await.ok();
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let tmp_jpg = ctx.paths.cache_dir.join(format!("mcp_inspect_{uid}.jpg"));

    let mut sampled_timestamps: Vec<f64> = Vec::new();
    let ok_render = if is_image {
        let vf = format!(
            "scale='min({max_side},iw)':'min({max_side},ih)':force_original_aspect_ratio=decrease"
        );
        run_ffmpeg_quick(
            &ctx.paths.ffmpeg_bin,
            &["-y", "-v", "error", "-i"],
            &abs,
            &["-frames:v", "1", "-vf", &vf, "-q:v", "4"],
            &tmp_jpg,
        )
        .await
    } else if let Some(t) = args.get("timeSec").and_then(|v| v.as_f64()) {
        let dur = probed.as_ref().map(|p| p.duration_sec).unwrap_or(5.0).max(0.1);
        let ts = t.clamp(0.0, (dur - 0.05).max(0.0));
        sampled_timestamps.push((ts * 100.0).round() / 100.0);
        let vf = format!(
            "scale='min({max_side},iw)':'min({max_side},ih)':force_original_aspect_ratio=decrease"
        );
        run_ffmpeg_quick(
            &ctx.paths.ffmpeg_bin,
            &["-y", "-v", "error", "-ss", &format!("{ts:.3}"), "-i"],
            &abs,
            &["-frames:v", "1", "-vf", &vf, "-q:v", "4"],
            &tmp_jpg,
        )
        .await
    } else {
        let n = args
            .get("gridFrames")
            .and_then(|v| v.as_u64())
            .unwrap_or(4)
            .clamp(1, 4) as usize;
        let dur = probed.as_ref().map(|p| p.duration_sec).unwrap_or(5.0).max(0.2);
        let tile = match n {
            1 => "1x1",
            2 => "2x1",
            _ => "2x2",
        };
        let cell_w = if n == 1 { max_side } else { (max_side / 2).max(240) };
        let fps_rate = (n as f64 / dur).max(0.05);
        for i in 0..n {
            let ts = dur * (i as f64 + 0.5) / n as f64;
            sampled_timestamps.push((ts * 100.0).round() / 100.0);
        }
        let vf = format!(
            "fps={fps_rate:.4},scale={cell_w}:-2:force_original_aspect_ratio=decrease,tile={tile}:padding=6:margin=6:color=0x181a20"
        );
        let rendered = run_ffmpeg_quick(
            &ctx.paths.ffmpeg_bin,
            &["-y", "-v", "error", "-i"],
            &abs,
            &["-frames:v", "1", "-vf", &vf, "-q:v", "4"],
            &tmp_jpg,
        )
        .await;
        if rendered {
            true
        } else {
            // 极短视频兜底取首帧
            run_ffmpeg_quick(
                &ctx.paths.ffmpeg_bin,
                &["-y", "-v", "error", "-i"],
                &abs,
                &["-frames:v", "1", "-vf", &format!("scale='min({max_side},iw)':-2"), "-q:v", "4"],
                &tmp_jpg,
            )
            .await
        }
    };

    let mut images = Vec::new();
    let mut preview_bytes = 0usize;
    if ok_render && tmp_jpg.is_file() {
        if let Ok(bytes) = tokio::fs::read(&tmp_jpg).await {
            preview_bytes = bytes.len();
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            images.push(("image/jpeg".to_string(), b64));
        }
        let _ = tokio::fs::remove_file(&tmp_jpg).await;
    }

    Ok(McpToolOutput {
        data: json!({
            "relPath": rel,
            "kind": if is_video { "video" } else { "image" },
            "probed": probed,
            "sampledTimestampsSec": sampled_timestamps,
            "previewBytes": preview_bytes,
            "hasPreviewImage": !images.is_empty(),
        }),
        images,
    })
}

async fn run_ffmpeg_quick(
    ffmpeg_bin: &Path,
    pre_args: &[&str],
    input: &Path,
    post_args: &[&str],
    output: &Path,
) -> bool {
    if !ffmpeg_bin.exists() {
        return false;
    }
    let mut cmd = Command::new(ffmpeg_bin);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.stdin(Stdio::null());
    cmd.args(pre_args).arg(input).args(post_args).arg(output);
    matches!(cmd.output().await, Ok(o) if o.status.success() && output.is_file())
}

async fn tool_capture_video_frame(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let video_rel = req_str(args, "videoRelPath")?;
    let vid_abs = ctx.paths.resolve_safe_rel_path(&video_rel)?;
    let position = opt_str(args, "position").unwrap_or_else(|| "time".to_string());
    let time_sec = match position.as_str() {
        "first" => 0.05,
        "last" => {
            let info = ffmpeg::probe_video(&ctx.paths, &vid_abs).await.ok();
            info.map(|i| (i.duration_sec - 0.08).max(0.0)).unwrap_or(0.0)
        }
        _ => args.get("timeSec").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0),
    };

    let proj_dir = store::project_dir(&ctx.paths, &project_id)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let out_png = proj_dir.join("assets").join(format!("frame_{uid}.png"));
    ffmpeg::capture_frame(&ctx.paths, &vid_abs, time_sec, &out_png).await?;
    let rel_path = ctx
        .paths
        .to_rel_path(&out_png)
        .ok_or_else(|| AppError::msg("无法计算截帧相对路径"))?;

    Ok(McpToolOutput::json(json!({
        "relPath": rel_path,
        "timeSec": time_sec,
    })))
}

async fn tool_extract_audio(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let video_rel = req_str(args, "videoRelPath")?;
    let vid_abs = ctx.paths.resolve_safe_rel_path(&video_rel)?;
    let proj_dir = store::project_dir(&ctx.paths, &project_id)?;
    let uid = &Uuid::new_v4().simple().to_string()[..10];
    let out_wav = proj_dir.join("assets").join(format!("audio_{uid}.wav"));
    ffmpeg::extract_audio(&ctx.paths, &vid_abs, &out_wav).await?;
    let probed = ffmpeg::probe_video(&ctx.paths, &out_wav).await.ok();
    let rel_path = ctx
        .paths
        .to_rel_path(&out_wav)
        .ok_or_else(|| AppError::msg("无法计算音轨相对路径"))?;

    Ok(McpToolOutput::json(json!({
        "relPath": rel_path,
        "durationSec": probed.as_ref().map(|p| p.duration_sec),
    })))
}

async fn tool_director_list_projects(ctx: &McpContext) -> AppResult<McpToolOutput> {
    let items = store::list_projects(&ctx.paths)?;
    Ok(McpToolOutput::json(json!({
        "count": items.len(),
        "projects": items,
    })))
}

async fn tool_director_get_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let compact = args.get("compact").and_then(|v| v.as_bool()).unwrap_or(false);
    let proj = store::get_project(&ctx.paths, &project_id)?;
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &proj, compact, false,
    )))
}

async fn tool_director_create_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let title = opt_str(args, "title");
    let template = opt_str(args, "template");
    let aspect = opt_str(args, "aspectRatio");
    let mut proj = store::create_project(
        &ctx.paths,
        title,
        template.as_deref(),
        aspect.as_deref(),
    )?;

    if let Some(cp) = args.get("commonPrompt").and_then(|v| v.as_str()) {
        proj.shared.common_prompt = cp.trim().to_string();
    }
    if let Some(arr) = args.get("shots").and_then(|v| v.as_array()) {
        if !arr.is_empty() {
            let mut next_shots = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let mut s = store::make_default_shot(i + 1, "r2v", "");
                apply_shot_patch(&mut s, item, &proj.shared);
                next_shots.push(s);
            }
            proj.shots = next_shots;
        }
    }

    let saved = store::save_project(&ctx.paths, proj)?;
    ctx.emit_projects_changed(Some(&saved.id));
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &saved, false, true,
    )))
}

async fn tool_director_update_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let mut proj = store::get_project(&ctx.paths, &project_id)?;

    if let Some(t) = opt_str(args, "title") {
        proj.title = t;
    }
    if let Some(d) = args.get("description").and_then(|v| v.as_str()) {
        proj.description = d.trim().to_string();
    }
    if let Some(cp) = args.get("commonPrompt").and_then(|v| v.as_str()) {
        proj.shared.common_prompt = cp.trim().to_string();
    }
    if let Some(ce) = args.get("commonEnabled").and_then(|v| v.as_bool()) {
        proj.shared.common_enabled = ce;
    }
    if let Some(vtm) = args.get("videoTrackMuted").and_then(|v| v.as_bool()) {
        proj.video_track_muted = vtm;
    }
    if let Some(vtv) = args.get("videoTrackVolume").and_then(|v| v.as_f64()) {
        proj.video_track_volume = vtv.clamp(0.0, 2.0);
    }

    if let Some(canvas) = args.get("canvas").and_then(|v| v.as_object()) {
        if let Some(ar) = canvas.get("aspectRatio").and_then(|v| v.as_str()) {
            proj.canvas.aspect_ratio = ar.trim().to_string();
        }
        if let Some(mp) = canvas.get("megapixels").and_then(|v| v.as_f64()) {
            proj.canvas.megapixels = mp.clamp(0.2, 2.5);
        }
        if let Some(cw) = canvas.get("customWidth").and_then(|v| v.as_u64()) {
            proj.canvas.custom_width = (cw as u32).clamp(256, 4096);
        }
        if let Some(ch) = canvas.get("customHeight").and_then(|v| v.as_u64()) {
            proj.canvas.custom_height = (ch as u32).clamp(256, 4096);
        }
        if let Some(fps) = canvas.get("fps").and_then(|v| v.as_u64()) {
            proj.canvas.fps = (fps as u32).clamp(12, 60);
        }
        if let Some(am) = canvas.get("audioMode").and_then(|v| v.as_str()) {
            if matches!(am, "generate" | "mute" | "source") {
                proj.canvas.audio_mode = am.to_string();
            }
        }
    }

    if let Some(pipe) = args.get("pipeline").and_then(|v| v.as_object()) {
        if let Some(preset) = pipe.get("preset").and_then(|v| v.as_str()) {
            if matches!(preset, "turbo_draft" | "standard" | "spectral_fast" | "master_vsr") {
                proj.pipeline.preset = preset.to_string();
            }
        }
        if let Some(steps) = pipe.get("steps").and_then(|v| v.as_u64()) {
            proj.pipeline.steps = (steps as u32).clamp(1, 60);
        }
        if let Some(cfg) = pipe.get("cfg").and_then(|v| v.as_f64()) {
            proj.pipeline.cfg = cfg.clamp(1.0, 12.0);
        }
        if let Some(neg) = pipe.get("negativePrompt").and_then(|v| v.as_str()) {
            proj.pipeline.negative_prompt = neg.to_string();
        }
        if let Some(sampler) = pipe.get("sampler").and_then(|v| v.as_str()) {
            proj.pipeline.sampler = sampler.to_string();
        }
        if let Some(seed) = pipe.get("seed").and_then(|v| v.as_i64()) {
            proj.pipeline.seed = seed;
        }
        if let Some(ars) = pipe.get("autoRandomSeed").and_then(|v| v.as_bool()) {
            proj.pipeline.auto_random_seed = ars;
        }
        if let Some(utl) = pipe.get("useTurboLora").and_then(|v| v.as_bool()) {
            proj.pipeline.use_turbo_lora = utl;
        }
        if let Some(ts) = pipe.get("turboStrength").and_then(|v| v.as_f64()) {
            proj.pipeline.turbo_strength = ts.clamp(0.1, 2.0);
        }
        if let Some(te) = pipe.get("turboEngine").and_then(|v| v.as_str()) {
            if matches!(te, "auto" | "anyflow2" | "pih3_4step" | "pih3_2step" | "fasth3") {
                proj.pipeline.turbo_engine = te.to_string();
            }
        }
        if let Some(sm) = pipe.get("spectralMode").and_then(|v| v.as_str()) {
            if matches!(sm, "off" | "on" | "speed") {
                proj.pipeline.spectral_mode = sm.to_string();
            }
        }
        if let Some(sc) = pipe.get("stepCache").and_then(|v| v.as_str()) {
            if matches!(sc, "off" | "liteca" | "tea") {
                proj.pipeline.step_cache = sc.to_string();
            }
        }
        if let Some(up) = pipe.get("upscaler").and_then(|v| v.as_str()) {
            if matches!(up, "none" | "relayvsr" | "relayvsr-x4" | "seedvr2" | "seedvr2-7b") {
                proj.pipeline.upscaler = up.to_string();
            }
        }
        if let Some(lu) = pipe.get("latentUpscaler").and_then(|v| v.as_str()) {
            if matches!(lu, "none" | "h3_3d") {
                proj.pipeline.latent_upscaler = lu.to_string();
            }
        }
        if let Some(co) = pipe.get("codecOpsd").and_then(|v| v.as_bool()) {
            proj.pipeline.codec_opsd = co;
        }
        if let Some(wf) = pipe.get("windowFrames").and_then(|v| v.as_u64()) {
            proj.pipeline.window_frames = (wf as u32).min(362);
        }
        if let Some(wo) = pipe.get("windowOverlap").and_then(|v| v.as_u64()) {
            proj.pipeline.window_overlap = (wo as u32).min(120);
        }
        if let Some(v) = pipe.get("fl2vaModel") {
            proj.pipeline.fl2va_model = v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        if let Some(v) = pipe.get("ref2vaModel") {
            proj.pipeline.ref2va_model = v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        if let Some(v) = pipe.get("fl2vaTurboLora") {
            proj.pipeline.fl2va_turbo_lora = v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        if let Some(v) = pipe.get("ref2vaTurboLora") {
            proj.pipeline.ref2va_turbo_lora = v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    let saved = store::save_project(&ctx.paths, proj)?;
    ctx.emit_projects_changed(Some(&saved.id));
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &saved, false, true,
    )))
}

async fn tool_director_delete_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    store::delete_project(&ctx.paths, &project_id)?;
    ctx.emit_projects_changed(None);
    Ok(McpToolOutput::json(json!({ "ok": true, "deletedProjectId": project_id })))
}

async fn tool_director_manage_assets(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let action = req_str(args, "action")?;
    let kind = opt_str(args, "kind").unwrap_or_else(|| "image".to_string());
    if !matches!(kind.as_str(), "image" | "video" | "audio") {
        return Err(AppError::msg("kind 必须为 image / video / audio"));
    }

    let mut proj = store::get_project(&ctx.paths, &project_id)?;

    match action.as_str() {
        "add" => {
            let default_ext = match kind.as_str() {
                "video" => "mp4",
                "audio" => "wav",
                _ => "png",
            };
            let (rel_path, orig_name) = if let Some(url) = opt_str(args, "mediaUrl")
                .or_else(|| opt_str(args, "localPath").filter(|s| is_http_url(s)))
            {
                let downloaded =
                    download_remote_media_to_uploads(&ctx.paths, &url, default_ext).await?;
                let res = store::import_file_into_project(
                    &ctx.paths,
                    &project_id,
                    &downloaded,
                    "assets",
                );
                ctx.paths.cleanup_uploaded_temp_file(&downloaded);
                res?
            } else if let Some(lp) = opt_str(args, "localPath") {
                let p = PathBuf::from(&lp);
                let res = store::import_file_into_project(&ctx.paths, &project_id, &p, "assets");
                ctx.paths.cleanup_uploaded_temp_file(&p);
                res?
            } else if let Some(rp) = opt_str(args, "relPath") {
                let abs = ctx.paths.resolve_safe_rel_path(&rp)?;
                if !abs.is_file() {
                    return Err(AppError::msg(format!("文件不存在: {rp}")));
                }
                let prefix = format!("projects/{project_id}/");
                if rp.starts_with(&prefix) {
                    let name = abs
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("asset")
                        .to_string();
                    (rp, name)
                } else {
                    store::import_file_into_project(&ctx.paths, &project_id, &abs, "assets")?
                }
            } else {
                return Err(AppError::msg("add 需要传入 localPath、mediaUrl 或 relPath"));
            };

            let list = match kind.as_str() {
                "video" => &mut proj.shared.videos,
                "audio" => &mut proj.shared.audios,
                _ => &mut proj.shared.images,
            };
            let slot_idx = next_slot_index(list);
            let default_alias = match kind.as_str() {
                "video" => format!("参考视频{}", slot_idx + 1),
                "audio" => format!("参考音色{}", slot_idx + 1),
                _ => format!("角色{}", slot_idx + 1),
            };
            let alias = opt_str(args, "alias").unwrap_or(default_alias);
            let asset = DirectorAsset {
                id: format!("asset_{}", &Uuid::new_v4().simple().to_string()[..8]),
                kind: kind.clone(),
                slot_index: slot_idx,
                alias: alias.clone(),
                rel_path: rel_path.clone(),
                original_name: Some(orig_name),
                thumb_rel_path: None,
            };
            let mention_tag = format_mention_tag(&kind, slot_idx);
            let asset_id = asset.id.clone();
            list.push(asset);

            let saved = store::save_project(&ctx.paths, proj)?;
            ctx.emit_projects_changed(Some(&saved.id));
            Ok(McpToolOutput::json(json!({
                "ok": true,
                "asset": {
                    "id": asset_id,
                    "kind": kind,
                    "slotIndex": slot_idx,
                    "alias": alias,
                    "mentionTag": mention_tag,
                    "aliasTag": format!("@{alias}"),
                    "relPath": rel_path,
                }
            })))
        }
        "rename" => {
            let new_alias = req_str(args, "newAlias")?;
            let asset_id = opt_str(args, "assetId");
            let old_alias = opt_str(args, "alias");
            let list = match kind.as_str() {
                "video" => &mut proj.shared.videos,
                "audio" => &mut proj.shared.audios,
                _ => &mut proj.shared.images,
            };
            let target = list
                .iter_mut()
                .find(|a| {
                    asset_id.as_deref() == Some(a.id.as_str())
                        || old_alias.as_deref() == Some(a.alias.as_str())
                })
                .ok_or_else(|| AppError::msg("未找到目标资产"))?;
            target.alias = new_alias.clone();
            let slot_idx = target.slot_index;
            let saved = store::save_project(&ctx.paths, proj)?;
            ctx.emit_projects_changed(Some(&saved.id));
            Ok(McpToolOutput::json(json!({
                "ok": true,
                "alias": new_alias,
                "mentionTag": format_mention_tag(&kind, slot_idx)
            })))
        }
        "remove" => {
            let asset_id = opt_str(args, "assetId");
            let old_alias = opt_str(args, "alias");
            let list = match kind.as_str() {
                "video" => &mut proj.shared.videos,
                "audio" => &mut proj.shared.audios,
                _ => &mut proj.shared.images,
            };
            let pos = list
                .iter()
                .position(|a| {
                    asset_id.as_deref() == Some(a.id.as_str())
                        || old_alias.as_deref() == Some(a.alias.as_str())
                })
                .ok_or_else(|| AppError::msg("未找到目标资产"))?;
            let removed = list.remove(pos);
            let saved = store::save_project(&ctx.paths, proj)?;
            ctx.emit_projects_changed(Some(&saved.id));
            Ok(McpToolOutput::json(json!({
                "ok": true,
                "removedAssetId": removed.id,
                "removedAlias": removed.alias
            })))
        }
        "set_source_video" => {
            let (rel_path, orig_name) = if let Some(url) = opt_str(args, "mediaUrl")
                .or_else(|| opt_str(args, "localPath").filter(|s| is_http_url(s)))
            {
                let downloaded =
                    download_remote_media_to_uploads(&ctx.paths, &url, "mp4").await?;
                let res = store::import_file_into_project(
                    &ctx.paths,
                    &project_id,
                    &downloaded,
                    "assets",
                );
                ctx.paths.cleanup_uploaded_temp_file(&downloaded);
                res?
            } else if let Some(lp) = opt_str(args, "localPath") {
                let p = PathBuf::from(&lp);
                let res = store::import_file_into_project(&ctx.paths, &project_id, &p, "assets");
                ctx.paths.cleanup_uploaded_temp_file(&p);
                res?
            } else if let Some(rp) = opt_str(args, "relPath") {
                let abs = ctx.paths.resolve_safe_rel_path(&rp)?;
                if !abs.is_file() {
                    return Err(AppError::msg(format!("源视频文件不存在: {rp}")));
                }
                let prefix = format!("projects/{project_id}/");
                if rp.starts_with(&prefix) {
                    let name = abs
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("source.mp4")
                        .to_string();
                    (rp, name)
                } else {
                    store::import_file_into_project(&ctx.paths, &project_id, &abs, "assets")?
                }
            } else {
                return Err(AppError::msg(
                    "set_source_video 需要传入 localPath、mediaUrl 或 relPath",
                ));
            };

            let abs = ctx.paths.resolve_safe_rel_path(&rel_path)?;
            let probed = ffmpeg::probe_video(&ctx.paths, &abs).await.ok();
            let clip = DirectorSourceClip {
                id: format!("clip_{}", &Uuid::new_v4().simple().to_string()[..10]),
                rel_path: rel_path.clone(),
                original_name: Some(orig_name),
                width: probed.as_ref().map(|p| p.width).unwrap_or(0),
                height: probed.as_ref().map(|p| p.height).unwrap_or(0),
                fps: probed.as_ref().map(|p| p.fps).unwrap_or(24.0),
                duration_sec: probed.as_ref().map(|p| p.duration_sec).unwrap_or(5.0),
                frame_count: probed.as_ref().map(|p| p.frame_count).unwrap_or(120),
                has_audio: probed.as_ref().map(|p| p.has_audio).unwrap_or(false),
            };
            proj.source_timeline.clips = vec![clip.clone()];
            let saved = store::save_project(&ctx.paths, proj)?;
            ctx.emit_projects_changed(Some(&saved.id));
            Ok(McpToolOutput::json(json!({
                "ok": true,
                "sourceClip": clip,
            })))
        }
        "clear_source_video" => {
            proj.source_timeline.clips.clear();
            let saved = store::save_project(&ctx.paths, proj)?;
            ctx.emit_projects_changed(Some(&saved.id));
            Ok(McpToolOutput::json(json!({
                "ok": true,
                "sourceTimeline": saved.source_timeline,
            })))
        }
        other => Err(AppError::msg(format!("不支持的 action: {other}"))),
    }
}

async fn tool_director_arrange_shots(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let action = req_str(args, "action")?;
    let compact = args.get("compact").and_then(|v| v.as_bool()).unwrap_or(true);
    let mut proj = store::get_project(&ctx.paths, &project_id)?;
    let shared_snapshot = proj.shared.clone();

    match action.as_str() {
        "add" => {
            let patch = args.get("shot").unwrap_or(&Value::Null);
            let mut s = store::make_default_shot(proj.shots.len() + 1, "r2v", "");
            apply_shot_patch(&mut s, patch, &shared_snapshot);
            if let Some(ins) = args.get("insertIndex").and_then(|v| v.as_u64()) {
                let pos = (ins as usize).min(proj.shots.len());
                proj.shots.insert(pos, s);
            } else {
                proj.shots.push(s);
            }
        }
        "update" => {
            let patch = args
                .get("shot")
                .ok_or_else(|| AppError::msg("update 缺少 shot 对象"))?;
            let idx = locate_shot_index(&proj, args)?;
            apply_shot_patch(&mut proj.shots[idx], patch, &shared_snapshot);
        }
        "batch_update" => {
            let arr = args
                .get("updates")
                .and_then(|v| v.as_array())
                .ok_or_else(|| AppError::msg("batch_update 缺少 updates 数组"))?;
            for item in arr {
                let idx = locate_shot_index(&proj, item)?;
                let patch = item.get("shot").unwrap_or(item);
                apply_shot_patch(&mut proj.shots[idx], patch, &shared_snapshot);
            }
        }
        "remove" => {
            if proj.shots.len() <= 1 {
                return Err(AppError::msg("至少需保留 1 个分镜"));
            }
            let idx = locate_shot_index(&proj, args)?;
            proj.shots.remove(idx);
        }
        "reorder" => {
            let ids = args
                .get("orderShotIds")
                .and_then(|v| v.as_array())
                .ok_or_else(|| AppError::msg("reorder 缺少 orderShotIds 数组"))?;
            let mut by_id: BTreeMap<String, DirectorShot> = proj
                .shots
                .drain(..)
                .map(|s| (s.id.clone(), s))
                .collect();
            let mut reordered = Vec::new();
            for v in ids {
                if let Some(id) = v.as_str() {
                    if let Some(s) = by_id.remove(id) {
                        reordered.push(s);
                    }
                }
            }
            for (_, rest) in by_id {
                reordered.push(rest);
            }
            proj.shots = reordered;
        }
        "replace_all" => {
            let arr = args
                .get("shots")
                .and_then(|v| v.as_array())
                .ok_or_else(|| AppError::msg("replace_all 缺少 shots 数组"))?;
            if arr.is_empty() {
                return Err(AppError::msg("shots 数组不能为空"));
            }
            let mut next_shots = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let mut s = store::make_default_shot(i + 1, "r2v", "");
                apply_shot_patch(&mut s, item, &shared_snapshot);
                next_shots.push(s);
            }
            proj.shots = next_shots;
        }
        other => return Err(AppError::msg(format!("不支持的 action: {other}"))),
    }

    let saved = store::save_project(&ctx.paths, proj)?;
    ctx.emit_projects_changed(Some(&saved.id));
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &saved, compact, true,
    )))
}

fn locate_shot_index(proj: &DirectorProject, args: &Value) -> AppResult<usize> {
    if let Some(sid) = opt_str(args, "shotId") {
        return proj
            .shots
            .iter()
            .position(|s| s.id == sid)
            .ok_or_else(|| AppError::msg(format!("找不到分镜: {sid}")));
    }
    if let Some(idx) = args.get("shotIndex").and_then(|v| v.as_u64()) {
        let i = idx as usize;
        if i < proj.shots.len() {
            return Ok(i);
        }
        return Err(AppError::msg(format!("shotIndex 越界: {i}")));
    }
    Err(AppError::msg("请传入 shotId 或 shotIndex"))
}

async fn tool_director_validate_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let proj = store::get_project(&ctx.paths, &project_id)?;
    let cfg = ctx.config.read().await.clone();
    let filter_ids: Option<Vec<String>> = args.get("shotIds").and_then(|v| v.as_array()).map(|arr| {
        arr.iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    });
    let diag = build_project_diagnostics(
        &ctx.paths,
        &proj,
        filter_ids.as_deref(),
        true,
        Some(cfg.quant_profile.as_str()),
    );
    Ok(McpToolOutput::json(diag))
}

async fn tool_director_render_shot(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let app = ctx
        .app
        .as_ref()
        .ok_or_else(|| AppError::msg("当前上下文不支持执行渲染"))?;
    let media_server = ctx
        .media_server
        .as_ref()
        .ok_or_else(|| AppError::msg("本地媒体服务未就绪"))?;

    let project_id = req_str(args, "projectId")?;
    if args
        .get("freeVramBeforeRun")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let _ = ctx.supervisor.free_vram().await;
    }

    let proj = store::get_project(&ctx.paths, &project_id)?;
    let target_ids: Vec<String> = if let Some(sid) = opt_str(args, "shotId") {
        vec![sid]
    } else if let Some(arr) = args.get("shotIds").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    } else {
        proj.shots
            .iter()
            .filter(|s| s.selected_for_run)
            .map(|s| s.id.clone())
            .collect()
    };

    if target_ids.is_empty() {
        return Err(AppError::msg("没有可渲染的分镜 ID"));
    }

    let cfg = ctx.config.read().await.clone();
    let mut rendered_takes = Vec::new();

    for (idx, sid) in target_ids.iter().enumerate() {
        if idx > 0 && ctx.render_ctrl.is_cancelled() {
            break;
        }
        let latest = client::render_director_shot_with_source(
            app,
            &ctx.paths,
            media_server,
            &ctx.supervisor,
            &ctx.render_ctrl,
            &cfg,
            &project_id,
            sid,
            "mcp",
        )
        .await?;
        if let Some(shot) = latest.shots.iter().find(|s| s.id == *sid) {
            if let Some(take) = shot.takes.first() {
                rendered_takes.push(json!({
                    "shotId": sid,
                    "shotTitle": shot.title,
                    "take": take,
                }));
            }
        }
    }
    ctx.emit_projects_changed(Some(&project_id));

    Ok(McpToolOutput::json(json!({
        "ok": true,
        "projectId": project_id,
        "renderedCount": rendered_takes.len(),
        "takes": rendered_takes,
    })))
}

async fn tool_director_upscale_take(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let app = ctx
        .app
        .as_ref()
        .ok_or_else(|| AppError::msg("当前上下文不支持执行超分任务"))?;
    let media_server = ctx
        .media_server
        .as_ref()
        .ok_or_else(|| AppError::msg("本地媒体服务未就绪"))?;

    let project_id = req_str(args, "projectId")?;
    let shot_id = req_str(args, "shotId")?;
    let upscaler = opt_str(args, "upscaler").unwrap_or_else(|| "relayvsr".to_string());

    let proj = store::get_project(&ctx.paths, &project_id)?;
    let shot = proj
        .shots
        .iter()
        .find(|s| s.id == shot_id)
        .ok_or_else(|| AppError::msg("找不到目标分镜"))?;
    let take_id = opt_str(args, "takeId")
        .or_else(|| shot.active_take_id.clone())
        .or_else(|| shot.takes.first().map(|t| t.id.clone()))
        .ok_or_else(|| AppError::msg("该分镜尚未生成成片，无法超清放大"))?;

    let cfg = ctx.config.read().await.clone();
    let updated = client::upscale_shot_take_with_source(
        app,
        &ctx.paths,
        media_server,
        &ctx.supervisor,
        &ctx.render_ctrl,
        &cfg,
        &project_id,
        &shot_id,
        &take_id,
        &upscaler,
        "mcp",
    )
    .await?;
    ctx.emit_projects_changed(Some(&project_id));
    let new_take = updated
        .shots
        .iter()
        .find(|s| s.id == shot_id)
        .and_then(|s| s.takes.first());

    Ok(McpToolOutput::json(json!({
        "ok": true,
        "projectId": project_id,
        "shotId": shot_id,
        "take": new_take,
    })))
}

async fn tool_director_export_movie(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let scale_mode = opt_str(args, "scaleMode").unwrap_or_else(|| "native".to_string());
    let mute_audio = args.get("muteAudio").and_then(|v| v.as_bool()).unwrap_or(false);
    let out_path = opt_str(args, "outPath");

    let project = store::get_project(&ctx.paths, &project_id)?;
    let mut clip_paths: Vec<PathBuf> = Vec::new();
    let mut max_w = 0u32;
    let mut max_h = 0u32;
    for s in &project.shots {
        let active = s
            .active_take_id
            .as_deref()
            .and_then(|aid| s.takes.iter().find(|t| t.id == aid))
            .or_else(|| s.takes.first());
        if let Some(take) = active {
            if let Ok(abs) = ctx.paths.resolve_safe_rel_path(&take.rel_path) {
                if abs.is_file() {
                    if let (Some(tw), Some(th)) = (take.width, take.height) {
                        if tw * th > max_w * max_h {
                            max_w = tw;
                            max_h = th;
                        }
                    }
                    clip_paths.push(abs);
                }
            }
        }
    }
    if clip_paths.is_empty() {
        return Err(AppError::msg("当前工程没有已渲染的分镜成片"));
    }

    let (base_w, base_h) = compute_canvas_dimensions(
        &project.canvas.aspect_ratio,
        project.canvas.megapixels,
        project.canvas.custom_width,
        project.canvas.custom_height,
    );
    let (w, h) = match scale_mode.as_str() {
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
            if max_w >= 256 && max_h >= 256 {
                (max_w, max_h)
            } else {
                (base_w, base_h)
            }
        }
    };

    let target = match out_path {
        Some(p) => PathBuf::from(p),
        None => {
            let safe_title: String = project
                .title
                .chars()
                .map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                .take(30)
                .collect();
            let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
            ctx.paths.outputs_dir.join(format!(
                "{}_{}.mp4",
                if safe_title.is_empty() { "movie" } else { &safe_title },
                ts
            ))
        }
    };

    let any_solo = project.audio_tracks.iter().any(|t| t.solo);
    let mut extra_audio: Vec<AudioMixClip> = Vec::new();
    if !mute_audio {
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
                if let Ok(abs) = ctx.paths.resolve_safe_rel_path(&clip.rel_path) {
                    if abs.is_file() {
                        extra_audio.push(AudioMixClip {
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

    let refs: Vec<&Path> = clip_paths.iter().map(|p| p.as_path()).collect();
    let submitted_at = store::now_ms();
    let started = std::time::Instant::now();
    ffmpeg::export_movie(
        &ctx.paths,
        &refs,
        w,
        h,
        project.canvas.fps,
        mute_audio,
        project.video_track_muted,
        project.video_track_volume,
        &extra_audio,
        &target,
    )
    .await?;

    let out_rel = ctx.paths.to_rel_path(&target);
    let probed = ffmpeg::probe_video(&ctx.paths, &target).await.ok();
    let _ = history::record_generation(
        ctx.app.as_ref(),
        &ctx.paths,
        GenerationRecord {
            id: history::new_record_id(),
            source: "mcp".into(),
            source_label: history::source_label_for("mcp").into(),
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
            prompt: format!("{}（{} 个分镜合并成片）", project.title, clip_paths.len()),
            negative_prompt: None,
            model: Some("FFmpeg 多轨混音封装".into()),
            preset: Some(scale_mode),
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
            audio_mode: Some(if mute_audio { "mute" } else { "mix" }.into()),
            upscaler: None,
            ref_mode: None,
            first_frame_rel: None,
            last_frame_rel: None,
            ref_image_rels: Vec::new(),
            ref_video_rels: Vec::new(),
            ref_audio_rels: Vec::new(),
            source_rel_path: None,
            output_rel_path: out_rel.clone(),
            output_abs_path: Some(target.to_string_lossy().to_string()),
            thumb_rel_path: None,
            file_size_bytes: history::file_size_of_path(&target),
            execution_path: Some("ffmpeg".into()),
            error: None,
            extra_params: json!({
                "clipCount": clip_paths.len(),
                "mixedAudioClipCount": extra_audio.len(),
            }),
        },
    );

    Ok(McpToolOutput::json(json!({
        "ok": true,
        "outputPath": target.to_string_lossy().to_string(),
        "relPath": out_rel,
        "width": w,
        "height": h,
        "clipCount": clip_paths.len(),
        "mixedAudioClipCount": extra_audio.len(),
    })))
}

async fn tool_generate_workshop_image(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let media_server = ctx
        .media_server
        .as_ref()
        .ok_or_else(|| AppError::msg("本地媒体服务未就绪"))?;
    let project_id = req_str(args, "projectId")?;
    let prompt = req_str(args, "prompt")?;
    let mode = opt_str(args, "mode").unwrap_or_else(|| "generate".to_string());
    let width = args.get("width").and_then(|v| v.as_u64()).unwrap_or(1024) as u32;
    let height = args.get("height").and_then(|v| v.as_u64()).unwrap_or(1024) as u32;

    let source_rel_path = if let Some(url) = opt_str(args, "mediaUrl")
        .or_else(|| opt_str(args, "sourceRelPath").filter(|s| is_http_url(s)))
    {
        let downloaded = download_remote_media_to_uploads(&ctx.paths, &url, "png").await?;
        let imported =
            store::import_file_into_project(&ctx.paths, &project_id, &downloaded, "assets");
        ctx.paths.cleanup_uploaded_temp_file(&downloaded);
        Some(imported?.0)
    } else {
        opt_str(args, "sourceRelPath")
    };

    let ref_rel_paths: Vec<String> = args
        .get("refRelPaths")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let cfg = ctx.config.read().await.clone();
    let res = client::generate_workshop_image_with_source(
        ctx.app.as_ref(),
        &ctx.paths,
        media_server,
        &ctx.supervisor,
        &ctx.render_ctrl,
        &cfg,
        WorkshopImageRequest {
            project_id: project_id.clone(),
            mode,
            prompt,
            width,
            height,
            seed: args.get("seed").and_then(|v| v.as_i64()),
            model: opt_str(args, "model"),
            source_rel_path,
            ref_rel_paths,
            mask_rel_path: opt_str(args, "maskRelPath"),
            mask_feather: args
                .get("maskFeather")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            denoise: args.get("denoise").and_then(|v| v.as_f64()),
            snapback: args.get("snapback").and_then(|v| v.as_bool()),
        },
        "mcp",
    )
    .await?;

    let mut added_asset = Value::Null;
    if let Some(alias) = opt_str(args, "addToSharedAlias") {
        let mut proj = store::get_project(&ctx.paths, &project_id)?;
        let slot_idx = next_slot_index(&proj.shared.images);
        let asset = DirectorAsset {
            id: format!("asset_{}", &Uuid::new_v4().simple().to_string()[..8]),
            kind: "image".to_string(),
            slot_index: slot_idx,
            alias: alias.clone(),
            rel_path: res.media.rel_path.clone(),
            original_name: res.media.original_name.clone(),
            thumb_rel_path: None,
        };
        added_asset = json!({
            "id": asset.id,
            "slotIndex": slot_idx,
            "alias": alias,
            "mentionTag": format_mention_tag("image", slot_idx),
            "aliasTag": format!("@{alias}"),
        });
        proj.shared.images.push(asset);
        let _ = store::save_project(&ctx.paths, proj)?;
        ctx.emit_projects_changed(Some(&project_id));
    }

    Ok(McpToolOutput::json(json!({
        "ok": true,
        "media": res.media,
        "model": res.model,
        "width": res.width,
        "height": res.height,
        "sharedAsset": added_asset,
    })))
}

async fn tool_quick_run_video(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let app = ctx
        .app
        .as_ref()
        .ok_or_else(|| AppError::msg("当前上下文不支持执行视频渲染"))?;
    let media_server = ctx
        .media_server
        .as_ref()
        .ok_or_else(|| AppError::msg("本地媒体服务未就绪"))?;

    let raw_ref_images: Vec<String> = args
        .get("refImagePaths")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let raw_ref_videos: Vec<String> = args
        .get("refVideoPaths")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let raw_ref_audios: Vec<String> = args
        .get("refAudioPaths")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let req = QuickVideoRequest {
        prompt: req_str(args, "prompt")?,
        aspect_ratio: opt_str(args, "aspectRatio").unwrap_or_else(|| "16:9".to_string()),
        duration_sec: args
            .get("durationSec")
            .and_then(|v| v.as_f64())
            .unwrap_or(5.0),
        preset: opt_str(args, "preset").unwrap_or_else(|| "turbo_draft".to_string()),
        audio_mode: opt_str(args, "audioMode").unwrap_or_else(|| "generate".to_string()),
        ref_mode: opt_str(args, "refMode"),
        first_frame_path: resolve_quick_mcp_input(&ctx.paths, opt_str(args, "firstFramePath"), "png").await?,
        last_frame_path: resolve_quick_mcp_input(&ctx.paths, opt_str(args, "lastFramePath"), "png").await?,
        ref_image_paths: resolve_quick_mcp_input_list(&ctx.paths, raw_ref_images, "png").await?,
        ref_video_paths: resolve_quick_mcp_input_list(&ctx.paths, raw_ref_videos, "mp4").await?,
        ref_audio_paths: resolve_quick_mcp_input_list(&ctx.paths, raw_ref_audios, "wav").await?,
        seed: args.get("seed").and_then(|v| v.as_i64()),
        turbo_engine: opt_str(args, "turboEngine"),
        latent_upscale: args.get("latentUpscale").and_then(|v| v.as_bool()),
        codec_opsd: args.get("codecOpsd").and_then(|v| v.as_bool()),
    };

    let cfg = ctx.config.read().await.clone();
    let item = quick_lab::run_quick_video_with_source(
        app,
        &ctx.paths,
        media_server,
        &ctx.supervisor,
        &ctx.render_ctrl,
        &cfg,
        req,
        "mcp",
    )
    .await?;
    Ok(McpToolOutput::json(serde_json::to_value(item)?))
}

async fn tool_quick_run_image(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let app = ctx
        .app
        .as_ref()
        .ok_or_else(|| AppError::msg("当前上下文不支持执行图像生成"))?;
    let raw_refs: Vec<String> = args
        .get("refImagePaths")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let req = QuickImageRequest {
        mode: opt_str(args, "mode").unwrap_or_else(|| "generate".to_string()),
        prompt: req_str(args, "prompt")?,
        aspect_ratio: opt_str(args, "aspectRatio").unwrap_or_else(|| "16:9".to_string()),
        megapixels: args
            .get("megapixels")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0)
            .clamp(0.5, 16.0),
        source_image_path: resolve_quick_mcp_input(&ctx.paths, opt_str(args, "sourceImagePath"), "png").await?,
        ref_image_paths: resolve_quick_mcp_input_list(&ctx.paths, raw_refs, "png").await?,
        snapback: args.get("snapback").and_then(|v| v.as_bool()),
        seed: args.get("seed").and_then(|v| v.as_i64()),
        model: opt_str(args, "model"),
    };
    let cfg = ctx.config.read().await.clone();
    let item = quick_lab::run_quick_image_with_source(
        app,
        &ctx.paths,
        &ctx.supervisor,
        &ctx.render_ctrl,
        &cfg,
        req,
        "mcp",
    )
    .await?;
    Ok(McpToolOutput::json(serde_json::to_value(item)?))
}

async fn tool_quick_upscale_video(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let app = ctx
        .app
        .as_ref()
        .ok_or_else(|| AppError::msg("当前上下文不支持执行超清放大"))?;
    let media_server = ctx
        .media_server
        .as_ref()
        .ok_or_else(|| AppError::msg("本地媒体服务未就绪"))?;
    let raw_source = req_str(args, "sourcePath")?;
    let source_path = resolve_quick_mcp_input(&ctx.paths, Some(raw_source), "mp4")
        .await?
        .unwrap_or_default();
    let upscaler = opt_str(args, "upscaler").unwrap_or_else(|| "relayvsr".to_string());
    let options = quick_lab::QuickUpscaleOptions {
        scale: args.get("scale").and_then(|v| v.as_f64()),
        detail: args.get("detail").and_then(|v| v.as_f64()),
        interval: args.get("interval").and_then(|v| v.as_u64()).map(|n| n as u32),
        color_fix: opt_str(args, "colorFix"),
        noise: args.get("noise").and_then(|v| v.as_f64()),
        tile: args.get("tile").and_then(|v| v.as_u64()).map(|n| n as u32),
        tile_overlap: args
            .get("tileOverlap")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32),
        batch: args.get("batch").and_then(|v| v.as_u64()).map(|n| n as u32),
        overlap: args.get("overlap").and_then(|v| v.as_u64()).map(|n| n as u32),
        seed: args.get("seed").and_then(|v| v.as_i64()),
        prompt: opt_str(args, "prompt"),
        denoise: args.get("denoise").and_then(|v| v.as_f64()),
        steps: args.get("steps").and_then(|v| v.as_u64()).map(|n| n as u32),
    };
    let cfg = ctx.config.read().await.clone();
    let item = quick_lab::run_quick_upscale_with_source(
        app,
        &ctx.paths,
        media_server,
        &ctx.supervisor,
        &ctx.render_ctrl,
        &cfg,
        &source_path,
        &upscaler,
        options,
        "mcp",
    )
    .await?;
    Ok(McpToolOutput::json(serde_json::to_value(item)?))
}

async fn tool_quick_delete_output(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let item_id = req_str(args, "itemId")?;
    quick_lab::delete_history_item(&ctx.paths, &item_id)?;
    Ok(McpToolOutput::json(json!({ "ok": true, "deletedId": item_id })))
}

async fn tool_quick_promote_to_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let item_id = req_str(args, "itemId")?;
    let proj = quick_lab::promote_to_project(&ctx.paths, &item_id)?;
    ctx.emit_projects_changed(Some(&proj.id));
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &proj, false, false,
    )))
}

async fn tool_list_quick_outputs(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;
    let mut items = quick_lab::list_history(&ctx.paths)?;
    items.truncate(limit);
    Ok(McpToolOutput::json(json!({
        "count": items.len(),
        "items": items,
    })))
}

async fn tool_list_model_packs(ctx: &McpContext) -> AppResult<McpToolOutput> {
    let cfg = ctx.config.read().await.clone();
    let doc = doctor::run_doctor(&ctx.paths, &cfg).await.ok();
    let rec_id = doc
        .as_ref()
        .map(|d| d.recommendation.recommended_pack_id.as_str())
        .unwrap_or("video_core_int4");
    let packs = build_model_packs(&ctx.paths, &cfg, rec_id);
    let storage = compute_models_storage(&ctx.paths, &cfg);
    Ok(McpToolOutput::json(json!({
        "recommendedPackId": rec_id,
        "storage": storage,
        "packs": packs,
    })))
}

async fn tool_get_config(ctx: &McpContext) -> AppResult<McpToolOutput> {
    let cfg = ctx.config.read().await.clone();
    Ok(McpToolOutput::json(json!({
        "comfyuiModelsDir": cfg.comfyui_models_dir,
        "vramBudget": cfg.vram_budget,
        "ramBudget": cfg.ram_budget,
        "quantProfile": cfg.quant_profile,
        "videoVaePrecision": cfg.video_vae_precision,
        "idleUnloadSeconds": cfg.idle_unload_seconds,
        "downloadMirror": cfg.download_mirror,
        "platoKey": cfg.plato_key,
    })))
}

async fn tool_update_config(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let mut cfg = ctx.config.write().await;
    if let Some(v) = opt_str(args, "vramBudget") {
        cfg.vram_budget = v;
    }
    if let Some(v) = opt_str(args, "ramBudget") {
        cfg.ram_budget = v;
    }
    if let Some(v) = opt_str(args, "quantProfile") {
        if matches!(v.as_str(), "auto" | "int8" | "w4a8" | "nvfp4") {
            cfg.quant_profile = v;
        }
    }
    if let Some(v) = opt_str(args, "videoVaePrecision") {
        if matches!(v.as_str(), "auto" | "fp16") {
            cfg.video_vae_precision = v;
        }
    }
    if let Some(sec) = args.get("idleUnloadSeconds").and_then(|v| v.as_u64()) {
        cfg.idle_unload_seconds = sec.min(86400) as u32;
    }
    if let Some(v) = opt_str(args, "downloadMirror") {
        cfg.download_mirror = v;
    }
    if let Some(v) = args.get("comfyuiModelsDir") {
        cfg.comfyui_models_dir = v
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(v) = args.get("platoKey") {
        cfg.plato_key = v
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    ctx.paths.save_config(&cfg)?;
    let saved = cfg.clone();
    drop(cfg);

    let restart = args
        .get("restartEngine")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if restart {
        let _ = ctx.supervisor.restart(&saved).await;
    }
    Ok(McpToolOutput::json(json!({
        "ok": true,
        "restartedEngine": restart,
        "config": {
            "comfyuiModelsDir": saved.comfyui_models_dir,
            "vramBudget": saved.vram_budget,
            "ramBudget": saved.ram_budget,
            "quantProfile": saved.quant_profile,
            "videoVaePrecision": saved.video_vae_precision,
            "idleUnloadSeconds": saved.idle_unload_seconds,
            "downloadMirror": saved.download_mirror,
            "platoKey": saved.plato_key,
        }
    })))
}

async fn tool_cancel_render(ctx: &McpContext) -> AppResult<McpToolOutput> {
    let cancelled_job = ctx.render_ctrl.cancel().await;
    if let Some(job_id) = &cancelled_job {
        if let Some((port, api_key)) = ctx.supervisor.connection_info().await {
            let url = format!("http://127.0.0.1:{port}/v1/videos/{job_id}");
            let _ = ctx
                .supervisor
                .http()
                .delete(&url)
                .header("Authorization", format!("Bearer {api_key}"))
                .send()
                .await;
        }
    }
    Ok(McpToolOutput::json(json!({
        "ok": true,
        "cancelledJobId": cancelled_job,
    })))
}

async fn tool_list_assets(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    use std::collections::HashSet;

    let media_filter = opt_str(args, "mediaType").unwrap_or_else(|| "all".to_string());
    let search_low = opt_str(args, "search").map(|s| s.to_ascii_lowercase());
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(40)
        .clamp(1, 200) as usize;

    let mut items: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_asset = |rel: String,
                          thumb: Option<String>,
                          mtype: &str,
                          name: String,
                          source_label: &str,
                          subtitle: Option<String>,
                          created_at: i64| {
        if media_filter != "all" && media_filter != mtype {
            return;
        }
        let norm = rel.trim().replace('\\', "/");
        if norm.is_empty() || !seen.insert(norm.clone()) {
            return;
        }
        let Ok(abs) = ctx.paths.resolve_safe_rel_path(&norm) else {
            return;
        };
        if !abs.is_file() {
            return;
        }
        if let Some(kw) = &search_low {
            let hay = format!(
                "{} {} {} {}",
                name,
                source_label,
                subtitle.as_deref().unwrap_or(""),
                norm
            )
            .to_ascii_lowercase();
            if !hay.contains(kw) {
                return;
            }
        }
        items.push(json!({
            "mediaType": mtype,
            "relPath": norm,
            "thumbRelPath": thumb,
            "filename": name,
            "sourceLabel": source_label,
            "subtitle": subtitle,
            "createdAt": created_at,
        }));
    };

    if let Ok(qlist) = quick_lab::list_history(&ctx.paths) {
        for q in qlist {
            let is_img = q.kind == "image"
                || matches!(
                    Path::new(&q.rel_path)
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref(),
                    Some("png" | "jpg" | "jpeg" | "webp" | "bmp")
                );
            let mtype = if is_img { "image" } else { "video" };
            let label = match q.kind.as_str() {
                "image" => "快速静帧",
                "upscale" => "超清放大",
                _ => "快速视频",
            };
            push_asset(
                q.rel_path,
                q.thumb_rel_path,
                mtype,
                q.prompt.chars().take(36).collect(),
                label,
                q.model,
                q.created_at,
            );
        }
    }

    if let Ok(projects) = store::list_projects(&ctx.paths) {
        for sum in projects {
            let Ok(proj) = store::get_project(&ctx.paths, &sum.id) else {
                continue;
            };
            for shot in &proj.shots {
                for take in &shot.takes {
                    push_asset(
                        take.rel_path.clone(),
                        take.thumb_rel_path.clone(),
                        "video",
                        format!("{} · {}", proj.title, shot.title),
                        "分镜成片",
                        take.preset.clone(),
                        take.created_at,
                    );
                }
            }
            for img in &proj.shared.images {
                push_asset(
                    img.rel_path.clone(),
                    None,
                    "image",
                    if img.alias.is_empty() {
                        img.original_name.clone().unwrap_or_else(|| "剧组图片".into())
                    } else {
                        img.alias.clone()
                    },
                    "剧组图片",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
            for vid in &proj.shared.videos {
                push_asset(
                    vid.rel_path.clone(),
                    vid.thumb_rel_path.clone(),
                    "video",
                    if vid.alias.is_empty() {
                        vid.original_name.clone().unwrap_or_else(|| "剧组视频".into())
                    } else {
                        vid.alias.clone()
                    },
                    "剧组视频",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
            for aud in &proj.shared.audios {
                push_asset(
                    aud.rel_path.clone(),
                    None,
                    "audio",
                    if aud.alias.is_empty() {
                        aud.original_name.clone().unwrap_or_else(|| "剧组音频".into())
                    } else {
                        aud.alias.clone()
                    },
                    "剧组音频",
                    Some(proj.title.clone()),
                    proj.updated_at,
                );
            }
        }
    }

    if let Ok(entries) = std::fs::read_dir(&ctx.paths.outputs_dir) {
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
            if let Some(rel) = ctx.paths.to_rel_path(&p) {
                push_asset(rel, None, "video", name, "导出成片", None, mtime);
            }
        }
    }

    items.sort_by(|a, b| {
        let ta = a.get("createdAt").and_then(|v| v.as_i64()).unwrap_or(0);
        let tb = b.get("createdAt").and_then(|v| v.as_i64()).unwrap_or(0);
        tb.cmp(&ta)
    });
    let total = items.len();
    items.truncate(limit);
    Ok(McpToolOutput::json(json!({
        "total": total,
        "count": items.len(),
        "items": items,
    })))
}

async fn tool_detect_video_scenes(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let rel = req_str(args, "videoRelPath")?;
    let threshold = args
        .get("threshold")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.32)
        .clamp(0.05, 0.9);
    let min_scene_sec = args
        .get("minSceneSec")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.5)
        .clamp(0.3, 30.0);
    let abs = ctx.paths.resolve_safe_rel_path(&rel)?;
    if !abs.is_file() {
        return Err(AppError::msg("目标视频文件不存在"));
    }
    let res = ffmpeg::detect_scenes(&ctx.paths, &abs, threshold, min_scene_sec).await?;
    Ok(McpToolOutput::json(serde_json::to_value(res)?))
}

async fn tool_create_refmod(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let name = req_str(args, "name")?;
    let refs: Vec<String> = args
        .get("refRelPaths")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let desc = opt_str(args, "description");
    let cfg = ctx.config.read().await.clone();
    let safe_name =
        client::create_refmod(&ctx.paths, &ctx.render_ctrl, &cfg, &name, &refs, desc.as_deref())
            .await?;
    Ok(McpToolOutput::json(json!({
        "ok": true,
        "refmodId": safe_name,
        "refCount": refs.len(),
    })))
}

async fn tool_delete_refmod(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let name = req_str(args, "name")?;
    client::delete_refmod(&ctx.paths, &name)?;
    Ok(McpToolOutput::json(json!({
        "ok": true,
        "deletedRefmod": name,
    })))
}

async fn tool_history_list(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let query = GenerationHistoryQuery {
        media_kind: opt_str(args, "mediaKind"),
        source: opt_str(args, "source"),
        status: opt_str(args, "status"),
        project_id: opt_str(args, "projectId"),
        search: opt_str(args, "search"),
        limit: args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| (n as usize).clamp(1, 200))
            .or(Some(30)),
        offset: args.get("offset").and_then(|v| v.as_u64()).map(|n| n as usize),
    };
    let page = history::list_history(&ctx.paths, Some(query))?;
    Ok(McpToolOutput::json(serde_json::to_value(page)?))
}

async fn tool_history_get(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let record_id = req_str(args, "recordId")?;
    let rec = history::get_record(&ctx.paths, &record_id)?;
    Ok(McpToolOutput::json(serde_json::to_value(rec)?))
}

async fn tool_history_delete(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let record_id = req_str(args, "recordId")?;
    let delete_file = args
        .get("deleteFile")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let deleted = history::delete_record(ctx.app.as_ref(), &ctx.paths, &record_id, delete_file)?;
    Ok(McpToolOutput::json(json!({
        "ok": true,
        "deleted": deleted,
        "recordId": record_id,
    })))
}

async fn tool_director_duplicate_project(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let cloned = store::duplicate_project(&ctx.paths, &project_id)?;
    ctx.emit_projects_changed(Some(&cloned.id));
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &cloned, false, false,
    )))
}

async fn tool_director_manage_takes(ctx: &McpContext, args: &Value) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let shot_id = req_str(args, "shotId")?;
    let take_id = req_str(args, "takeId")?;
    let action = req_str(args, "action")?;

    let updated = match action.as_str() {
        "delete" => store::delete_take(&ctx.paths, &project_id, &shot_id, &take_id)?,
        "set_active" | "toggle_star" => {
            let mut proj = store::get_project(&ctx.paths, &project_id)?;
            let shot = proj
                .shots
                .iter_mut()
                .find(|s| s.id == shot_id)
                .ok_or_else(|| AppError::msg("未找到目标分镜"))?;
            let take = shot
                .takes
                .iter_mut()
                .find(|t| t.id == take_id)
                .ok_or_else(|| AppError::msg("未找到目标 Take 版本"))?;
            if action == "set_active" {
                shot.active_take_id = Some(take.id.clone());
            } else {
                take.starred = !take.starred;
            }
            store::save_project(&ctx.paths, proj)?
        }
        other => return Err(AppError::msg(format!("不支持的 take action: {other}"))),
    };
    ctx.emit_projects_changed(Some(&project_id));
    Ok(McpToolOutput::json(summarize_project_for_agent(
        &ctx.paths, &updated, true, false,
    )))
}

async fn tool_director_manage_audio_tracks(
    ctx: &McpContext,
    args: &Value,
) -> AppResult<McpToolOutput> {
    let project_id = req_str(args, "projectId")?;
    let action = req_str(args, "action")?;
    let mut proj = store::get_project(&ctx.paths, &project_id)?;

    match action.as_str() {
        "add_track" => {
            let role = opt_str(args, "role")
                .filter(|r| matches!(r.as_str(), "sfx" | "voice" | "bgm"))
                .unwrap_or_else(|| "sfx".to_string());
            let default_name = match role.as_str() {
                "voice" => "旁白轨",
                "bgm" => "配乐轨",
                _ => "音效轨",
            };
            let name = opt_str(args, "name")
                .unwrap_or_else(|| format!("{} {}", default_name, proj.audio_tracks.len() + 1));
            proj.audio_tracks.push(DirectorAudioTrack {
                id: format!("atrk_{}", &Uuid::new_v4().simple().to_string()[..8]),
                name,
                role,
                volume: args
                    .get("volume")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0)
                    .clamp(0.0, 2.0),
                muted: args.get("muted").and_then(|v| v.as_bool()).unwrap_or(false),
                solo: args.get("solo").and_then(|v| v.as_bool()).unwrap_or(false),
                locked: args.get("locked").and_then(|v| v.as_bool()).unwrap_or(false),
                clips: Vec::new(),
            });
        }
        "update_track" => {
            let track_id = req_str(args, "trackId")?;
            let trk = proj
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| AppError::msg("未找到目标音轨"))?;
            if let Some(n) = opt_str(args, "name") {
                trk.name = n;
            }
            if let Some(r) = opt_str(args, "role") {
                if matches!(r.as_str(), "sfx" | "voice" | "bgm") {
                    trk.role = r;
                }
            }
            if let Some(v) = args.get("volume").and_then(|v| v.as_f64()) {
                trk.volume = v.clamp(0.0, 2.0);
            }
            if let Some(m) = args.get("muted").and_then(|v| v.as_bool()) {
                trk.muted = m;
            }
            if let Some(s) = args.get("solo").and_then(|v| v.as_bool()) {
                trk.solo = s;
            }
            if let Some(l) = args.get("locked").and_then(|v| v.as_bool()) {
                trk.locked = l;
            }
        }
        "remove_track" => {
            let track_id = req_str(args, "trackId")?;
            proj.audio_tracks.retain(|t| t.id != track_id);
        }
        "add_clip" => {
            let track_id = req_str(args, "trackId")?;
            let (rel_path, default_name) = if let Some(url) = opt_str(args, "mediaUrl")
                .or_else(|| opt_str(args, "localPath").filter(|s| is_http_url(s)))
            {
                let downloaded = download_remote_media_to_uploads(&ctx.paths, &url, "wav").await?;
                let res = store::import_file_into_project(
                    &ctx.paths,
                    &project_id,
                    &downloaded,
                    "assets",
                );
                ctx.paths.cleanup_uploaded_temp_file(&downloaded);
                res?
            } else if let Some(lp) = opt_str(args, "localPath") {
                let p = PathBuf::from(&lp);
                let res = store::import_file_into_project(&ctx.paths, &project_id, &p, "assets");
                ctx.paths.cleanup_uploaded_temp_file(&p);
                let (rel, orig) = res?;
                (rel, orig)
            } else if let Some(rp) = opt_str(args, "relPath") {
                let abs = ctx.paths.resolve_safe_rel_path(&rp)?;
                if !abs.is_file() {
                    return Err(AppError::msg("音频文件不存在"));
                }
                let fname = abs
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("音频片段")
                    .to_string();
                (rp.replace('\\', "/"), fname)
            } else {
                return Err(AppError::msg("add_clip 需要传入 relPath、localPath 或 mediaUrl"));
            };

            let abs = ctx.paths.resolve_safe_rel_path(&rel_path)?;
            let probed_dur = ffmpeg::probe_video(&ctx.paths, &abs)
                .await
                .ok()
                .map(|p| p.duration_sec)
                .filter(|d| *d > 0.05)
                .unwrap_or(5.0);
            let peaks = ffmpeg::extract_audio_peaks(&ctx.paths, &abs, 96)
                .await
                .unwrap_or_default();

            let trk = proj
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| AppError::msg("未找到目标音轨"))?;
            let trim_start = args
                .get("trimStartSec")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .max(0.0);
            let dur = args
                .get("durationSec")
                .and_then(|v| v.as_f64())
                .unwrap_or_else(|| (probed_dur - trim_start).max(0.2))
                .max(0.1);
            trk.clips.push(DirectorAudioClip {
                id: format!("aclip_{}", &Uuid::new_v4().simple().to_string()[..8]),
                rel_path,
                name: opt_str(args, "name").unwrap_or(default_name),
                start_sec: args
                    .get("startSec")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .max(0.0),
                trim_start_sec: trim_start,
                duration_sec: dur,
                source_duration_sec: probed_dur,
                volume: args
                    .get("volume")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0)
                    .clamp(0.0, 2.0),
                fade_in_sec: args
                    .get("fadeInSec")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .max(0.0),
                fade_out_sec: args
                    .get("fadeOutSec")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .max(0.0),
                muted: args.get("muted").and_then(|v| v.as_bool()).unwrap_or(false),
                peaks,
            });
        }
        "update_clip" => {
            let track_id = req_str(args, "trackId")?;
            let clip_id = req_str(args, "clipId")?;
            let trk = proj
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| AppError::msg("未找到目标音轨"))?;
            let clip = trk
                .clips
                .iter_mut()
                .find(|c| c.id == clip_id)
                .ok_or_else(|| AppError::msg("未找到目标音频片段"))?;
            if let Some(n) = opt_str(args, "name") {
                clip.name = n;
            }
            if let Some(v) = args.get("startSec").and_then(|v| v.as_f64()) {
                clip.start_sec = v.max(0.0);
            }
            if let Some(v) = args.get("trimStartSec").and_then(|v| v.as_f64()) {
                clip.trim_start_sec = v.max(0.0);
            }
            if let Some(v) = args.get("durationSec").and_then(|v| v.as_f64()) {
                clip.duration_sec = v.max(0.1);
            }
            if let Some(v) = args.get("volume").and_then(|v| v.as_f64()) {
                clip.volume = v.clamp(0.0, 2.0);
            }
            if let Some(v) = args.get("fadeInSec").and_then(|v| v.as_f64()) {
                clip.fade_in_sec = v.max(0.0);
            }
            if let Some(v) = args.get("fadeOutSec").and_then(|v| v.as_f64()) {
                clip.fade_out_sec = v.max(0.0);
            }
            if let Some(m) = args.get("muted").and_then(|v| v.as_bool()) {
                clip.muted = m;
            }
        }
        "remove_clip" => {
            let track_id = req_str(args, "trackId")?;
            let clip_id = req_str(args, "clipId")?;
            let trk = proj
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| AppError::msg("未找到目标音轨"))?;
            trk.clips.retain(|c| c.id != clip_id);
        }
        other => return Err(AppError::msg(format!("不支持的 audio track action: {other}"))),
    }

    let saved = store::save_project(&ctx.paths, proj)?;
    ctx.emit_projects_changed(Some(&saved.id));
    Ok(McpToolOutput::json(json!({
        "ok": true,
        "projectId": saved.id,
        "audioTracks": saved.audio_tracks,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_alias_mentions_prefers_longest_and_skips_email() {
        let shared = DirectorSharedAssets {
            common_enabled: true,
            common_prompt: String::new(),
            images: vec![
                DirectorAsset {
                    id: "a1".into(),
                    kind: "image".into(),
                    slot_index: 0,
                    alias: "小猫".into(),
                    rel_path: "projects/p/assets/cat.png".into(),
                    original_name: None,
                    thumb_rel_path: None,
                },
                DirectorAsset {
                    id: "a2".into(),
                    kind: "image".into(),
                    slot_index: 2,
                    alias: "小猫侦探".into(),
                    rel_path: "projects/p/assets/detective.png".into(),
                    original_name: None,
                    thumb_rel_path: None,
                },
            ],
            videos: vec![],
            audios: vec![],
        };

        let out = normalize_prompt_alias_mentions(
            "@小猫侦探 和 @小猫 一起查看 test@小猫.com 与 @图1",
            &shared,
            None,
        );
        assert_eq!(out, "<Picture 3> 和 <Picture 1> 一起查看 test@小猫.com 与 <Picture 1>");
    }
}
