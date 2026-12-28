//! TELA Studio 内置 MCP 导演指南、MiniMax H3 提示词规范与预置 Prompt 模板。

use serde_json::{json, Value};

pub const MCP_SERVER_NAME: &str = "TELA Studio";
pub const MCP_SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MCP_SUPPORTED_PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
pub const MCP_DEFAULT_PROTOCOL: &str = "2025-06-18";

pub const MCP_INSTRUCTIONS: &str = "\
TELA Studio 全功能 MCP 服务端（支持本地桌面端与云端 WebUI 同端口 /mcp，基于 sfumato-ai/tela 裸机 CUDA 推理引擎）。
核心能力覆盖全客户端五大领域：
1. 系统、模型、配置与存储维护：观测 GPU / 显存 / 引擎运行态与全部已装模型能力（MiniMax-H3 Ref2VA/FL2VA、FastH3-OmniRef 8步、AnyFlow 2.0 4步、π-H3 1.5 DWD 4/2步、Viggle Remake Swap/Edit、ControlNet-Union v2、H3 Latent 3D 2x 潜空间超分、TaoMate-RefVSR 引导潜空间精修、CodecOPSD、Ideogram 4.6 多图编辑 / H3-Image 16MP、RelayVSR 2x/4x、SeedVR2 3B/7B、Video VAE FP16），读写显存/量化/解码精度配置，启停与释放显存，排查磁盘占用并清理缓存。
2. 快速创作工作坊：无需新建工程即可直接执行快速生视频（最长支持 30 秒单镜，>15 秒自动滑窗长镜；支持文生/首尾帧/全能参考、FastH3/AnyFlow2/π-H3 极速引擎、潜空间 3D 精修与 CodecOPSD 压缩令牌）、快速静帧生图与修图（H3-Image 最高 16MP / Ideogram 4.6 支持多参考图编辑与背景锁定）、独立 2x/4x 视频与静帧图片超清放大（含 TaoMate-RefVSR 提示词引导潜空间超分），并可一键转为导演台项目。
3. 全客户端生成历史与资源库：检索所有来源（快速创作、导演分镜、工作坊、超清、导出、MCP）的历史记录与完整生成参数，检索全量媒体资产库并支持视觉抽帧审片与 FFmpeg 智能切镜检测。
4. 导演台全链路编排：新建/复制/修改/删除工程、导出与导入 .mmxpack.zip 工程包（tela_director_export_pack / tela_director_import_pack）、管理剧组共享资产池与源视频时间轴（set_source_video）、制作与删除 RefMod 角色固定卡（tela_create_refmod / tela_delete_refmod，自动保存封面缩略图）、编排分镜轨道（支持分镜局部参考 refs/refVideos/refAudios、Viggle Remake Swap/Edit + 关键帧定锚、ControlNet 结构控制与作用区间、无损配音 dubMode、参考图分辨率 refImageSize、局部蒙版与人脸修复、30 秒滑窗长镜）、管理 Take 版本、编排多轨音频、零成本静态预检、单镜/批量渲染、2x/4x 超分与多轨混音导出。
5. 云端防超时异步任务：所有耗时 GPU/FFmpeg 工具均支持传入 `async: true` 立即返回 `taskId`，配合 `tela_get_task_status` 轮询进度与结果，彻底避免云端 HTTPS 反代 504 网关超时；所有 GPU 任务服务端自动串行互斥，不会互相抢占或中断。

导演分镜核心准则（编写分镜前请优先读取资源 tela://director/prompt-guide 与 tela://director/guide）：
- 用影视导演思维写分镜：明确机位视角、景别阶梯、段内时间切镜（5 秒推荐 2 子镜）与声画卡点；中文对白使用 MiniMax H3 原生 <d>[中文] 台词。</d> 配合说话人 (S1)/(S2)。
- commonPrompt 可放全片通用影像美学、焦段景深、声画基调，并支持通过 @别名 / <Picture/Video/Audio N> 引用全局资产（未引用的全局资产不会传入，全局 + 当前分镜合并计数受单镜 9 图 / 3 视频 / 3 音频上限约束）。
- 单镜提示词可直接写 @别名（如 @女主）或 <Picture N>，服务端自动归一化并在渲染时紧凑重排槽位。
- 远程 HTTP MCP 客户端上传本地文件请使用同端口 `POST /api/upload`（`multipart/form-data`，携带相同 `Authorization: Bearer <mcp_token>`），将返回的 `paths[0]` 作为 `localPath` 传入资产导入或快捷创作工具。
- 编排完成后先调用 tela_director_validate_project 零成本预检，再提交渲染，渲染完成后可用 tela_inspect_media 抽帧审片。";

pub const DIRECTOR_GUIDE_MARKDOWN: &str = r#"# TELA Studio 视频导演台 AI 编排实操手册

## 1. 标准作业流
1. **环境探测**：调用 `tela_get_system_status` 查看 GPU 型号、显存、TELA 引擎运行状态、全部已装模型能力（Ref2VA / FL2VA / FastH3 / Viggle Remake Swap&Edit / ControlNet-Union v2 / AnyFlow 2.0 / π-H3 1.5 DWD / CodecOPSD / Latent 3D / TaoMate-RefVSR / H3-Image 16MP / Ideogram 4.6 / RelayVSR 2x&4x / SeedVR2 3B&7B / Video VAE FP16）与工程列表。
2. **阅读导演规范**：写分镜前读取 `tela://director/prompt-guide`，确认中文导演五段式、`<d>` 原生对白与 `commonPrompt` 隔离规则。
3. **准备视觉资产**：
   - 如已有工程，先用 `tela_director_get_project` 查看共享资产池、源视频时间轴与分镜，并用 `tela_inspect_media` 亲眼查看现有角色/场景原图画风。
   - 若缺角色图或场景图，可直接调用 `tela_generate_workshop_image`（支持 `model="ideogram"` / `"h3_image"`、`refRelPaths` 多图参考、最高 16MP、`snapback`、蒙版重绘与远程 `mediaUrl`），并传 `addToSharedAlias` 一步注册到项目公共资产池。
   - 若有本机或远程素材（图片/视频/音频），调用 `tela_director_manage_assets(action="add", localPath/mediaUrl/relPath, alias="...")` 导入；若要进行视频重绘、Viggle Remake 或无损配音，请先调用 `tela_director_manage_assets(action="set_source_video", ...)` 导入源视频；角色固定卡可通过 `tela_create_refmod` / `tela_delete_refmod` 创建与删除。
4. **编排轨道与高级模型**：
   - 用 `tela_director_update_project` 设置画幅比例、预设档位（`turbo_draft` / `spectral_fast` / `standard` / `master_vsr`）、极速加速引擎（`turboEngine`: `auto`/`anyflow2`/`pih3_4step`/`pih3_2step`/`fasth3`）、潜空间超分（`latentUpscaler`: `none`/`h3_3d`）、像素超分（`upscaler`: `none`/`relayvsr`/`relayvsr-x4`/`seedvr2`/`seedvr2-7b`）、`codecOpsd` 与纯净 `commonPrompt`。
   - 用 `tela_director_arrange_shots` 执行 `replace_all` / `add` / `update` / `batch_update` / `reorder` / `remove`。单镜时长支持 `0.5–30` 秒（超过 15 秒自动开启滑窗长镜恒定显存）；支持 `remakeEnabled`/`remakeMode`（`swap`/`edit`）/`remakePins`、`controlRelPath`/`controlStrength`/`controlStart`/`controlEnd`、`dubMode`、`refImageSize`（`match`/`max`/`1024`/`1280`/`1536`）、`sourceStartSec`/`sourceEndSec`、`maskRelPath`/`facefix` 等全部高级字段。
5. **预检、异步渲染与抽帧审片**：
   - 渲染前务必调用 `tela_director_validate_project` 执行零成本静态预检（检查空提示词、悬空标签、残留 `@`、文件缺失、ControlNet/Remake/Dub/超分互斥冲突、对白语速与 17k+5 帧对齐）。
   - 云端环境渲染或超分耗时较长（30–240 秒），强烈建议在 `tela_director_render_shot` / `tela_quick_run_video` / `tela_director_upscale_take` / `tela_quick_upscale_video` / `tela_director_export_movie` 时传入 `async: true` 立即获取 `taskId`，随后轮询 `tela_get_task_status` 等待完成，避免反代 504 超时。
   - 出片后调用 `tela_inspect_media`（传 `relPath`）抽取关键帧审片，满意后再调用 `tela_director_export_movie` 混音导出完整 MP4 成片。

## 2. 资产引用与模型互斥协议
- 单镜提示词支持写 **`@别名`**（如 `@豆包`、`@客厅`）或标准 **`<Picture 1>` / `<Video 1>` / `<Audio 1>`**。
- 服务端会自动将 `@别名` 解析为对应槽位标签，且渲染编译器仅把当前分镜实际提及的素材送入 TELA，并自动紧凑重排编号（单镜上限：9 图 / 3 视频 / 3 音频）。
- 同场景连续动作设 `continuityFromPrev: true`（TELA 自动走原生 `--extend` 尾帧顺延续写）；跨场景切镜务必设 `continuityFromPrev: false`。
- 关键引擎约束：ControlNet 仅支持 INT8/BF16 且 ≤15 秒单镜；`dubMode` 与 `remakeEnabled` 互斥；像素超分（RelayVSR/SeedVR2）与潜空间 3D 超分（`h3_3d`）不能同时生效。
"#;

pub const H3_PROMPT_GUIDE_MARKDOWN: &str = r#"# MiniMax H3 导演级分镜提示词规范（TELA Studio）

## 1. 核心原则：用导演思维替代流水账
1. **拍摄机位与视角**：正面平视 / 斜前方45° / 侧面水平 / 过肩 OTS / 贴地低机位仰拍 / 高位俯拍。
2. **景别阶梯与纵深**：全景 → 中景 → 中近景 → 近景 → 特写；善用前景虚化元素 + 中景主体 + 背景环境的三层纵深。
3. **段内切镜节奏**：5 秒黄金密度 = 2 个子镜（如 `[子镜1 · 0.0-2.6秒]` -> `[子镜2 · 2.6-5.0秒]`），每个子镜仅采用 1 种明确运镜（固定 / 慢推 / 平移 / 移焦 / 急推 / 环绕）。
4. **原生对白与声画卡点**：对白使用 MiniMax H3 原生 `<d>[中文] 台词。</d>` + 稳定说话人 `(S1)`/`(S2)`，5 秒内中文对白建议 ≤ 26 字，说完交代闭嘴或表情收尾；常规对白镜写 `无配乐` 避免每 5 秒切换背景音乐造成割裂。

## 2. 全局提示词（`commonPrompt`）安全写法
仅描述全片通用美学、焦段景深、剪辑节奏与 24fps/32kHz 声画基准，**严禁包含任何角色名、场景名或 `@别名`/`<Picture N>`**：
```text
【全局影像美学】现代电影质感，35mm至50mm定焦自然浅景深，色彩干净克制，材质与光影真实细腻。
【全局导演纪律】段内切镜利落、轴线稳定；每个子镜只采用一种顺滑克制的运镜，善用前景层次与反应切。
【全局声画基准】24帧流畅动态搭配32kHz清晰立体声，微表情自然，中文对白口型精准同步，无多余字幕水印。
```

## 3. 单镜五段式模板（直接写 `@别名` 自动归一化为 `<Picture N>`）
```text
【主体与空间绑定】
- @女主：保持五官、发型与服装完整一致。
- @咖啡馆：雨夜暖光玻璃窗边的木桌与咖啡杯。

【导演机位与视觉策略】
以温暖慢推中景建立氛围，2.8秒处切入过肩特写捕捉眼神变化。

【时间线分镜与表演】
[子镜1 · 0.0-2.8秒] 机位在 @咖啡馆 窗边斜前方45度平视拍中景，前景虚化带出雨滴窗框，镜头缓慢前推。@女主 (S1) 轻晃咖啡杯微笑开口：<d>[中文] 雨好像快停了。</d> 说完轻抿嘴唇。
[子镜2 · 2.8-5.0秒] 2.8秒处硬切近景特写，固定机位。焦点落在 @女主 微微扬起的眉眼，窗外霓虹倒影在她眸中闪烁。

【环境音效与声画节点】
窗外细雨轻敲玻璃、咖啡馆轻柔环境底噪与瓷杯轻碰声。

【背景配乐】
无配乐
```
"#;

pub fn list_mcp_resources() -> Value {
    json!({
        "resources": [
            {
                "uri": "tela://system/status",
                "name": "本机 GPU、TELA 引擎与模型资产实时概况",
                "description": "当前显卡型号、显存余量、TELA 推理引擎状态、已安装模型清单与工程数量",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://models/packs",
                "name": "模型中心套餐安装状态与存储占用",
                "description": "所有核心视频/加速 LoRA/超清放大/静帧解码器套餐的安装进度、推荐方案与磁盘占用",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://history/recent",
                "name": "最近生成历史记录（全来源聚合）",
                "description": "最近 30 条涵盖快速创作、导演分镜、工作坊、超清与导出成片的生成记录摘要",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://director/projects",
                "name": "导演台工程列表",
                "description": "本机所有 TELA Studio 视频导演台工程摘要",
                "mimeType": "application/json"
            },
            {
                "uri": "tela://director/guide",
                "name": "TELA Studio 视频导演台 AI 编排实操手册",
                "description": "公共资产 @别名/<Picture N> 协议、工作坊生图、分镜编排、预检与审片工作流",
                "mimeType": "text/markdown"
            },
            {
                "uri": "tela://director/prompt-guide",
                "name": "MiniMax H3 导演级分镜提示词规范",
                "description": "全局/单镜安全分工、中文五段式、段内时间切镜与原生 <d> 对白规范",
                "mimeType": "text/markdown"
            }
        ]
    })
}

pub fn list_mcp_resource_templates() -> Value {
    json!({
        "resourceTemplates": [
            {
                "uriTemplate": "tela://director/projects/{projectId}",
                "name": "指定导演台工程完整轨道详情",
                "description": "按工程 ID 读取完整画布、管线、公共资产池、分镜轨道、多轨音频与 Take 版本",
                "mimeType": "application/json"
            },
            {
                "uriTemplate": "tela://history/{recordId}",
                "name": "单条生成历史完整详情",
                "description": "按记录 ID 查看提交时间、生成耗时、完整提示词、模型与全部生成参数",
                "mimeType": "application/json"
            }
        ]
    })
}

pub fn list_mcp_prompts() -> Value {
    json!({
        "prompts": [
            {
                "name": "tela_short_drama_director",
                "description": "TELA Studio 多镜短片全流程导演模板：识图 -> 补资产 -> 中文导演五段式编排 -> 零成本预检 -> 试拍审片。",
                "arguments": [
                    { "name": "theme", "description": "短片主题、故事梗概或视觉要求（必填）", "required": true },
                    { "name": "durationSec", "description": "目标总时长秒数，默认 30", "required": false },
                    { "name": "projectId", "description": "可选：已有导演台工程 ID；省略则新建工程", "required": false },
                    { "name": "style", "description": "可选：视觉风格偏好（如电影写实/都市轻喜剧/赛博霓虹）", "required": false }
                ]
            },
            {
                "name": "tela_h3_prompt_rewrite",
                "description": "将口语创意改写为符合 MiniMax H3 规范的中文导演五段式分镜提示词。",
                "arguments": [
                    { "name": "idea", "description": "原始画面、动作与台词构想（必填）", "required": true },
                    { "name": "mode", "description": "目标模式：r2v / t2v / i2v / fl2v / v2v，默认 r2v", "required": false },
                    { "name": "durationSec", "description": "目标分镜时长（秒），默认 5", "required": false },
                    { "name": "assets", "description": "可选：可用资产说明（如 @女主, @咖啡馆）", "required": false }
                ]
            },
            {
                "name": "tela_shot_qc_review",
                "description": "对已渲染分镜调用 tela_inspect_media 抽帧审片，并输出返工优化建议。",
                "arguments": [
                    { "name": "projectId", "description": "目标导演台工程 ID（必填）", "required": true },
                    { "name": "shotId", "description": "可选：仅审指定分镜 ID；省略则审全部已出片分镜", "required": false }
                ]
            }
        ]
    })
}

pub fn get_mcp_prompt(name: &str, args: &Value) -> Result<Value, String> {
    let get_str = |k: &str| {
        args.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    match name.trim() {
        "tela_short_drama_director" => {
            let theme = get_str("theme");
            if theme.is_empty() {
                return Err("参数 theme 不能为空".to_string());
            }
            let dur = {
                let s = get_str("durationSec");
                if s.is_empty() { "30".to_string() } else { s }
            };
            let style = {
                let s = get_str("style");
                if s.is_empty() { "电影写实质感".to_string() } else { s }
            };
            let pid = get_str("projectId");
            let target = if pid.is_empty() {
                "新建一个导演台工程并编排".to_string()
            } else {
                format!("在已有工程 `{pid}` 中编排")
            };
            let text = format!(
                "请作为 TELA Studio 资深影视导演，{target}一部总时长约 {dur} 秒、风格为「{style}」的多镜短片，核心主题：{theme}。\n\n\
                请按以下 5 步执行：\n\
                1. 读取资源 `tela://director/prompt-guide` 确认中文导演五段式与 `<d>` 对白规范；调用 `tela_get_system_status` 确认模型就绪情况。\n\
                2. 若已有工程，先调用 `tela_director_get_project` 并使用 `tela_inspect_media` 查看现有公共资产原图。\n\
                3. 如缺少角色或场景图且具备静帧模型，用 `tela_generate_workshop_image` 生成并一步加入共享资产池。\n\
                4. 用 `tela_director_update_project` 写入纯净 `commonPrompt`，再用 `tela_director_arrange_shots` 按五段式编排分镜轨道（同场景连续设 `continuityFromPrev: true`，跨场景切镜设 `false`）。\n\
                5. 调用 `tela_director_validate_project` 确认 0 错误后再汇报用户或按指示提交渲染。"
            );
            Ok(json!({
                "description": "多镜短片全流程导演编排指令",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        "tela_h3_prompt_rewrite" => {
            let idea = get_str("idea");
            if idea.is_empty() {
                return Err("参数 idea 不能为空".to_string());
            }
            let mode = {
                let s = get_str("mode");
                if s.is_empty() { "r2v".to_string() } else { s }
            };
            let dur = {
                let s = get_str("durationSec");
                if s.is_empty() { "5".to_string() } else { s }
            };
            let assets = get_str("assets");
            let asset_line = if assets.is_empty() {
                String::new()
            } else {
                format!("\n可用参考资产：{assets}")
            };
            let text = format!(
                "请先读取 `tela://director/prompt-guide`，将以下创意改写为 `{mode}` 模式的中文导演五段式分镜提示词（时长 {dur} 秒）：\n\
                原始构想：{idea}{asset_line}\n\n\
                要求：严格输出【主体与空间绑定】【导演机位与视觉策略】【时间线分镜与表演】【环境音效与声画节点】【背景配乐】五段，含清晰子镜时间切点与 `<d>[中文] ...</d>` 原生对白。"
            );
            Ok(json!({
                "description": "MiniMax H3 导演级分镜提示词改写指令",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        "tela_shot_qc_review" => {
            let pid = get_str("projectId");
            if pid.is_empty() {
                return Err("参数 projectId 不能为空".to_string());
            }
            let sid = get_str("shotId");
            let scope = if sid.is_empty() {
                "全部已渲染分镜".to_string()
            } else {
                format!("分镜 `{sid}`")
            };
            let text = format!(
                "请对导演台工程 `{pid}` 的{scope}执行视觉与轨道质检：\n\
                1. 调用 `tela_director_get_project` 与 `tela_director_validate_project` 检查轨道、引用与预检告警。\n\
                2. 对已出片分镜的 `activeTake.relPath` 调用 `tela_inspect_media` 抽取关键帧审片，检查机位切镜、人物一致性与画面穿帮。\n\
                3. 输出逐镜结论与优化后的五段式提示词建议。"
            );
            Ok(json!({
                "description": "导演台分镜抽帧审片与返工诊断指令",
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }))
        }
        other => Err(format!("未知 MCP Prompt 模板: {other}")),
    }
}
