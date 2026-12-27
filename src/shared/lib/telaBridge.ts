import { invoke as tauriInvoke } from '@tauri-apps/api/core'
import { listen as tauriListen, type UnlistenFn } from '@tauri-apps/api/event'
import { open as tauriOpen, save as tauriSave } from '@tauri-apps/plugin-dialog'
import { openUrl as tauriOpenUrl } from '@tauri-apps/plugin-opener'
import type {
  AppConfig,
  BootstrapInfo,
  DetectShotsResponse,
  DirectorProject,
  DirectorProjectSummary,
  DirectorSourceClip,
  DoctorReport,
  DownloadProgressEvent,
  EngineStatus,
  GenerationHistoryPage,
  GenerationHistoryQuery,
  GenerationRecord,
  HistoryAssetItem,
  ImportedMediaResponse,
  JobProgressEvent,
  LicenseBundle,
  McpAccessMode,
  McpStatus,
  ModelPackInfo,
  ModelsStorageSummary,
  ProbedAudioInfo,
  QuickImageRequest,
  QuickOutputItem,
  QuickVideoRequest,
  WorkshopImageRequest,
  WorkshopImageResponse
} from '@/shared/types/director'

let mediaBaseUrl = ''
let mediaToken = ''

export function isTauriRuntime(): boolean {
  return (
    typeof window !== 'undefined' &&
    Boolean(
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ ||
        (window as unknown as Record<string, unknown>).__TAURI__
    )
  )
}

export function configureMediaServer(baseUrl: string, token: string) {
  mediaBaseUrl = baseUrl
  mediaToken = token
}

export function buildMediaUrl(relPath: string | null | undefined): string {
  if (!relPath || !mediaToken) return ''
  if (isTauriRuntime() && !mediaBaseUrl) return ''
  const norm = relPath.trim().replace(/\\/g, '/')
  return `${mediaBaseUrl}/media?token=${encodeURIComponent(mediaToken)}&path=${encodeURIComponent(norm)}`
}

export function buildDownloadUrl(path: string | null | undefined): string {
  if (!path || !mediaToken) return ''
  const norm = path.trim()
  return `${mediaBaseUrl}/api/download?token=${encodeURIComponent(mediaToken)}&path=${encodeURIComponent(norm)}`
}

function triggerBrowserDownload(path: string) {
  const url = buildDownloadUrl(path)
  if (!url) return
  const a = document.createElement('a')
  a.href = url
  a.download = ''
  a.style.display = 'none'
  document.body.appendChild(a)
  a.click()
  document.body.removeChild(a)
}

async function rpcInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauriRuntime()) {
    return tauriInvoke<T>(cmd, args)
  }
  const resp = await fetch(`/api/invoke/${encodeURIComponent(cmd)}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(args ?? {})
  })
  const text = await resp.text()
  let parsed: unknown = null
  if (text) {
    try {
      parsed = JSON.parse(text)
    } catch {
      parsed = text
    }
  }
  if (!resp.ok) {
    const msg =
      parsed && typeof parsed === 'object' && 'error' in parsed && typeof (parsed as { error?: unknown }).error === 'string'
        ? (parsed as { error: string }).error
        : typeof parsed === 'string' && parsed.trim()
          ? parsed
          : `请求失败 (${resp.status})`
    throw new Error(msg)
  }
  return parsed as T
}

// WebUI 共享 SSE 事件总线（单连接复用，断线自动重连）
type EventHandler = (payload: unknown) => void
let sharedEventSource: EventSource | null = null
const sseListeners = new Map<string, Set<EventHandler>>()

function ensureSseConnected() {
  if (sharedEventSource || typeof EventSource === 'undefined') return
  const es = new EventSource('/api/events')
  es.addEventListener('tela', (ev) => {
    try {
      const parsed = JSON.parse((ev as MessageEvent<string>).data) as {
        event?: string
        payload?: unknown
      }
      if (!parsed.event) return
      const set = sseListeners.get(parsed.event)
      if (set) {
        for (const fn of set) {
          fn(parsed.payload)
        }
      }
    } catch {
      // ignore malformed SSE chunk
    }
  })
  sharedEventSource = es
}

async function subscribeEvent<T>(eventName: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  if (isTauriRuntime()) {
    return tauriListen<T>(eventName, (e) => cb(e.payload))
  }
  ensureSseConnected()
  const handler: EventHandler = (p) => cb(p as T)
  let set = sseListeners.get(eventName)
  if (!set) {
    set = new Set()
    sseListeners.set(eventName, set)
  }
  set.add(handler)
  return () => {
    sseListeners.get(eventName)?.delete(handler)
  }
}

export async function uploadBrowserFiles(files: FileList | File[]): Promise<string[]> {
  const arr = Array.from(files)
  if (arr.length === 0) return []
  const form = new FormData()
  for (const f of arr) {
    form.append('file', f, f.name)
  }
  const resp = await fetch('/api/upload', {
    method: 'POST',
    body: form
  })
  const data = (await resp.json().catch(() => ({}))) as { paths?: string[]; error?: string }
  if (!resp.ok) {
    throw new Error(data.error || `上传文件失败 (${resp.status})`)
  }
  return Array.isArray(data.paths) ? data.paths : []
}

function pickAndUploadBrowserFiles(accept: string, multiple: boolean): Promise<string[]> {
  return new Promise((resolve, reject) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.accept = accept
    input.multiple = multiple
    input.style.position = 'fixed'
    input.style.left = '-9999px'
    let settled = false
    const cleanup = () => {
      window.removeEventListener('focus', onWindowFocus)
      input.remove()
    }
    const onWindowFocus = () => {
      setTimeout(() => {
        if (!settled && (!input.files || input.files.length === 0)) {
          settled = true
          cleanup()
          resolve([])
        }
      }, 450)
    }
    input.onchange = () => {
      if (settled) return
      settled = true
      const files = input.files ? Array.from(input.files) : []
      cleanup()
      if (files.length === 0) {
        resolve([])
        return
      }
      uploadBrowserFiles(files).then(resolve).catch(reject)
    }
    window.addEventListener('focus', onWindowFocus)
    document.body.appendChild(input)
    input.click()
  })
}

export const telaApi = {
  getBootstrapInfo: () => rpcInvoke<BootstrapInfo>('get_bootstrap_info'),
  runDoctor: () => rpcInvoke<DoctorReport>('run_doctor'),
  getConfig: () => rpcInvoke<AppConfig>('get_config'),
  saveConfig: (config: AppConfig) => rpcInvoke<AppConfig>('save_config', { config }),

  mcpGetStatus: () => rpcInvoke<McpStatus>('mcp_get_status'),
  mcpSetEnabled: (enabled: boolean) => rpcInvoke<McpStatus>('mcp_set_enabled', { enabled }),
  mcpSetPort: (port: number) => rpcInvoke<McpStatus>('mcp_set_port', { port }),
  mcpSetAccessMode: (accessMode: McpAccessMode) =>
    rpcInvoke<McpStatus>('mcp_set_access_mode', { accessMode }),
  mcpRegenerateToken: () => rpcInvoke<McpStatus>('mcp_regenerate_token'),

  engineStart: () => rpcInvoke<EngineStatus>('engine_start'),
  engineRestart: () => rpcInvoke<EngineStatus>('engine_restart'),
  engineStop: () => rpcInvoke<EngineStatus>('engine_stop'),
  engineStatus: () => rpcInvoke<EngineStatus>('engine_status'),
  engineFreeVram: () => rpcInvoke<EngineStatus>('engine_free_vram'),

  listProjects: () => rpcInvoke<DirectorProjectSummary[]>('list_projects'),
  getProject: (projectId: string) => rpcInvoke<DirectorProject>('get_project', { projectId }),
  createProject: (title?: string, template?: string, aspectRatio?: string) =>
    rpcInvoke<DirectorProject>('create_project', {
      title: title || null,
      template: template || null,
      aspectRatio: aspectRatio || null
    }),
  renameProject: (projectId: string, title: string) =>
    rpcInvoke<DirectorProjectSummary>('rename_project', { projectId, title }),
  duplicateProject: (projectId: string) =>
    rpcInvoke<DirectorProject>('duplicate_project', { projectId }),
  openProjectFolder: (projectId: string) => {
    if (!isTauriRuntime()) return Promise.resolve()
    return rpcInvoke<void>('open_project_folder', { projectId })
  },
  saveProject: (project: DirectorProject) => rpcInvoke<DirectorProject>('save_project', { project }),
  deleteProject: (projectId: string) => rpcInvoke<void>('delete_project', { projectId }),

  importProjectMedia: (projectId: string, sourcePath: string, kind: 'image' | 'video' | 'audio') =>
    rpcInvoke<ImportedMediaResponse>('import_project_media', { projectId, sourcePath, kind }),
  importProjectMediaFromRel: (
    projectId: string,
    sourceRelPath: string,
    kind: 'image' | 'video' | 'audio'
  ) =>
    rpcInvoke<ImportedMediaResponse>('import_project_media_from_rel', {
      projectId,
      sourceRelPath,
      kind
    }),
  probeProjectAudio: (relPath: string) =>
    rpcInvoke<ProbedAudioInfo>('probe_project_audio', { relPath }),
  importSourceClip: (projectId: string, sourcePath: string) =>
    rpcInvoke<DirectorSourceClip>('import_source_clip', { projectId, sourcePath }),
  importSourceClipFromRel: (projectId: string, sourceRelPath: string) =>
    rpcInvoke<DirectorSourceClip>('import_source_clip_from_rel', { projectId, sourceRelPath }),
  listHistoryAssets: (limit?: number) =>
    rpcInvoke<HistoryAssetItem[]>('list_history_assets', { limit: limit ?? 120 }),
  saveShotMaskPng: (projectId: string, pngBytes: number[]) =>
    rpcInvoke<string>('save_shot_mask_png', { projectId, pngBytes }),
  removeProjectFile: (projectId: string, relPath: string) =>
    rpcInvoke<void>('remove_project_file', { projectId, relPath }),
  deleteShotTake: (projectId: string, shotId: string, takeId: string) =>
    rpcInvoke<DirectorProject>('delete_shot_take', { projectId, shotId, takeId }),

  captureVideoFrame: (projectId: string, videoRelPath: string, timeSec: number) =>
    rpcInvoke<ImportedMediaResponse>('capture_video_frame', { projectId, videoRelPath, timeSec }),
  extractVideoAudio: (projectId: string, videoRelPath: string) =>
    rpcInvoke<ImportedMediaResponse>('extract_video_audio', { projectId, videoRelPath }),
  detectVideoScenes: (videoRelPath: string, threshold?: number, minSceneSec?: number) =>
    rpcInvoke<DetectShotsResponse>('detect_video_scenes', {
      videoRelPath,
      threshold: threshold ?? null,
      minSceneSec: minSceneSec ?? null
    }),

  exportProjectMovie: async (
    projectId: string,
    outPath?: string,
    scaleMode?: 'native' | 'canvas' | '1080p' | '2x',
    muteAudio?: boolean
  ) => {
    const saved = await rpcInvoke<string>('export_project_movie', {
      projectId,
      outPath: outPath || null,
      scaleMode: scaleMode || null,
      muteAudio: muteAudio ?? false
    })
    if (!isTauriRuntime() && saved) {
      triggerBrowserDownload(saved)
    }
    return saved
  },
  exportProjectPack: async (projectId: string, outZipPath: string) => {
    const saved = await rpcInvoke<string>('export_project_pack', { projectId, outZipPath })
    if (!isTauriRuntime() && saved) {
      triggerBrowserDownload(saved)
    }
    return saved
  },
  importProjectPack: (zipPath: string) =>
    rpcInvoke<DirectorProject>('import_project_pack', { zipPath }),

  runDirectorShot: (projectId: string, shotId: string) =>
    rpcInvoke<DirectorProject>('run_director_shot', { projectId, shotId }),
  runDirectorBatch: (projectId: string, shotIds: string[]) =>
    rpcInvoke<DirectorProject>('run_director_batch', { projectId, shotIds }),
  cancelRenderJobs: () => rpcInvoke<void>('cancel_render_jobs'),
  upscaleShotTake: (projectId: string, shotId: string, takeId: string, upscaler: string) =>
    rpcInvoke<DirectorProject>('upscale_shot_take', { projectId, shotId, takeId, upscaler }),
  generateWorkshopImage: (request: WorkshopImageRequest) =>
    rpcInvoke<WorkshopImageResponse>('generate_workshop_image', { request }),

  createRefmod: (name: string, refRelPaths: string[], description?: string) =>
    rpcInvoke<string>('create_refmod', { name, refRelPaths, description: description || null }),
  listRefmods: () => rpcInvoke<string[]>('list_refmods'),

  listModelPacks: () => rpcInvoke<ModelPackInfo[]>('list_model_packs'),
  downloadModelPack: (packId: string) => rpcInvoke<void>('download_model_pack', { packId }),
  downloadModelFile: (packId: string, fileId: string) =>
    rpcInvoke<void>('download_model_file', { packId, fileId }),
  cancelModelDownload: (packId: string) => rpcInvoke<void>('cancel_model_download', { packId }),
  deleteModelFile: (destRel: string) => rpcInvoke<void>('delete_model_file', { destRel }),
  getModelsStorageSummary: () => rpcInvoke<ModelsStorageSummary>('get_models_storage_summary'),
  readLicenseNotices: () => rpcInvoke<LicenseBundle>('read_license_notices'),
  openExternalUrl: async (url: string) => {
    if (isTauriRuntime()) {
      try {
        await tauriOpenUrl(url)
        return
      } catch {
        // fallback below
      }
    }
    window.open(url, '_blank', 'noopener,noreferrer')
  },

  onJobProgress: (cb: (ev: JobProgressEvent) => void): Promise<UnlistenFn> =>
    subscribeEvent<JobProgressEvent>('tela://job-progress', cb),
  onDownloadProgress: (cb: (ev: DownloadProgressEvent) => void): Promise<UnlistenFn> =>
    subscribeEvent<DownloadProgressEvent>('tela://download-progress', cb),
  onProjectsChanged: (
    cb: (ev: { projectId?: string | null; source?: string; ts?: number }) => void
  ): Promise<UnlistenFn> =>
    subscribeEvent<{ projectId?: string | null; source?: string; ts?: number }>(
      'tela://projects-changed',
      cb
    ),
  onHistoryChanged: (
    cb: (ev: { recordId?: string | null; source?: string; ts?: number }) => void
  ): Promise<UnlistenFn> =>
    subscribeEvent<{ recordId?: string | null; source?: string; ts?: number }>(
      'tela://history-changed',
      cb
    ),

  pickMediaFiles: async (kind: 'image' | 'video' | 'audio', multiple = true): Promise<string[]> => {
    if (!isTauriRuntime()) {
      const accept =
        kind === 'image'
          ? '.png,.jpg,.jpeg,.webp,.bmp,image/*'
          : kind === 'video'
            ? '.mp4,.mov,.mkv,.webm,.avi,video/*'
            : '.wav,.mp3,.flac,.aac,.m4a,.ogg,audio/*'
      return pickAndUploadBrowserFiles(accept, multiple)
    }
    const filters =
      kind === 'image'
        ? [{ name: '图片', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp'] }]
        : kind === 'video'
          ? [{ name: '视频', extensions: ['mp4', 'mov', 'mkv', 'webm', 'avi'] }]
          : [{ name: '音频', extensions: ['wav', 'mp3', 'flac', 'aac', 'm4a', 'ogg'] }]
    const res = await tauriOpen({ multiple, filters })
    if (!res) return []
    return Array.isArray(res) ? res : [res]
  },

  pickFolder: async (title = '选择目录'): Promise<string | null> => {
    if (!isTauriRuntime()) {
      const val = window.prompt(`${title}（请输入服务器绝对路径，例如 /root/cloud/models）`, '')
      return val && val.trim() ? val.trim() : null
    }
    const res = await tauriOpen({ directory: true, multiple: false, title })
    return typeof res === 'string' ? res : null
  },

  pickPackZipToImport: async (): Promise<string | null> => {
    if (!isTauriRuntime()) {
      const paths = await pickAndUploadBrowserFiles('.zip,application/zip', false)
      return paths[0] ?? null
    }
    const res = await tauriOpen({
      multiple: false,
      title: '导入导演工程包',
      filters: [{ name: '导演工程包', extensions: ['zip'] }]
    })
    return typeof res === 'string' ? res : null
  },

  pickExportMoviePath: async (defaultName: string): Promise<string | null> => {
    if (!isTauriRuntime()) {
      return `__web_auto__:${defaultName}`
    }
    return tauriSave({
      title: '导出完整影片',
      defaultPath: `${defaultName}.mp4`,
      filters: [{ name: 'MP4 视频', extensions: ['mp4'] }]
    })
  },

  pickExportPackPath: async (defaultName: string): Promise<string | null> => {
    if (!isTauriRuntime()) {
      return `__web_auto__:${defaultName}`
    }
    return tauriSave({
      title: '导出导演工程包',
      defaultPath: `${defaultName}.mmxpack.zip`,
      filters: [{ name: '工程包', extensions: ['zip'] }]
    })
  },

  openLocalPath: async (path: string) => {
    if (!isTauriRuntime()) {
      if (/\.(mp4|mov|webm|png|jpg|jpeg|webp|wav|mp3|zip)$/i.test(path.trim())) {
        triggerBrowserDownload(path)
      } else if (navigator.clipboard) {
        await navigator.clipboard.writeText(path).catch(() => {})
      }
      return
    }
    return rpcInvoke<void>('open_path_in_os', { path })
  },
  revealLocalPath: async (path: string) => {
    if (!isTauriRuntime()) {
      if (/\.(mp4|mov|webm|png|jpg|jpeg|webp|wav|mp3|zip)$/i.test(path.trim())) {
        triggerBrowserDownload(path)
      } else if (navigator.clipboard) {
        await navigator.clipboard.writeText(path).catch(() => {})
      }
      return
    }
    return rpcInvoke<void>('reveal_path_in_os', { path })
  },
  revealProjectFile: async (relPath: string) => {
    if (!isTauriRuntime()) {
      triggerBrowserDownload(relPath)
      return
    }
    return rpcInvoke<void>('reveal_project_file', { relPath })
  },

  listQuickOutputs: () => rpcInvoke<QuickOutputItem[]>('list_quick_outputs'),
  deleteQuickOutput: (itemId: string) => rpcInvoke<void>('delete_quick_output', { itemId }),
  stageQuickInput: (sourcePath: string) => rpcInvoke<string>('stage_quick_input', { sourcePath }),
  quickRunVideo: (request: QuickVideoRequest) =>
    rpcInvoke<QuickOutputItem>('quick_run_video', { request }),
  quickRunImage: (request: QuickImageRequest) =>
    rpcInvoke<QuickOutputItem>('quick_run_image', { request }),
  quickUpscaleVideo: (sourcePath: string, upscaler: string) =>
    rpcInvoke<QuickOutputItem>('quick_upscale_video', { sourcePath, upscaler }),
  promoteQuickToProject: (itemId: string) =>
    rpcInvoke<DirectorProject>('promote_quick_to_project', { itemId }),

  listGenerationHistory: (query?: GenerationHistoryQuery) =>
    rpcInvoke<GenerationHistoryPage>('list_generation_history', { query: query ?? null }),
  getGenerationRecord: (recordId: string) =>
    rpcInvoke<GenerationRecord>('get_generation_record', { recordId }),
  deleteGenerationRecord: (recordId: string, deleteFile = false) =>
    rpcInvoke<boolean>('delete_generation_record', { recordId, deleteFile }),
  clearFailedGenerationRecords: () => rpcInvoke<number>('clear_failed_generation_records')
}
