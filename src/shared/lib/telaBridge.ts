import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open, save } from '@tauri-apps/plugin-dialog'
import { openUrl } from '@tauri-apps/plugin-opener'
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

export function configureMediaServer(baseUrl: string, token: string) {
  mediaBaseUrl = baseUrl
  mediaToken = token
}

export function buildMediaUrl(relPath: string | null | undefined): string {
  if (!relPath || !mediaBaseUrl || !mediaToken) return ''
  const norm = relPath.trim().replace(/\\/g, '/')
  return `${mediaBaseUrl}/media?token=${encodeURIComponent(mediaToken)}&path=${encodeURIComponent(norm)}`
}

export const telaApi = {
  getBootstrapInfo: () => invoke<BootstrapInfo>('get_bootstrap_info'),
  runDoctor: () => invoke<DoctorReport>('run_doctor'),
  getConfig: () => invoke<AppConfig>('get_config'),
  saveConfig: (config: AppConfig) => invoke<AppConfig>('save_config', { config }),

  mcpGetStatus: () => invoke<McpStatus>('mcp_get_status'),
  mcpSetEnabled: (enabled: boolean) => invoke<McpStatus>('mcp_set_enabled', { enabled }),
  mcpSetPort: (port: number) => invoke<McpStatus>('mcp_set_port', { port }),
  mcpSetAccessMode: (accessMode: McpAccessMode) =>
    invoke<McpStatus>('mcp_set_access_mode', { accessMode }),
  mcpRegenerateToken: () => invoke<McpStatus>('mcp_regenerate_token'),

  engineStart: () => invoke<EngineStatus>('engine_start'),
  engineRestart: () => invoke<EngineStatus>('engine_restart'),
  engineStop: () => invoke<EngineStatus>('engine_stop'),
  engineStatus: () => invoke<EngineStatus>('engine_status'),
  engineFreeVram: () => invoke<EngineStatus>('engine_free_vram'),

  listProjects: () => invoke<DirectorProjectSummary[]>('list_projects'),
  getProject: (projectId: string) => invoke<DirectorProject>('get_project', { projectId }),
  createProject: (title?: string, template?: string, aspectRatio?: string) =>
    invoke<DirectorProject>('create_project', {
      title: title || null,
      template: template || null,
      aspectRatio: aspectRatio || null
    }),
  renameProject: (projectId: string, title: string) =>
    invoke<DirectorProjectSummary>('rename_project', { projectId, title }),
  duplicateProject: (projectId: string) =>
    invoke<DirectorProject>('duplicate_project', { projectId }),
  openProjectFolder: (projectId: string) =>
    invoke<void>('open_project_folder', { projectId }),
  saveProject: (project: DirectorProject) => invoke<DirectorProject>('save_project', { project }),
  deleteProject: (projectId: string) => invoke<void>('delete_project', { projectId }),

  importProjectMedia: (projectId: string, sourcePath: string, kind: 'image' | 'video' | 'audio') =>
    invoke<ImportedMediaResponse>('import_project_media', { projectId, sourcePath, kind }),
  importProjectMediaFromRel: (
    projectId: string,
    sourceRelPath: string,
    kind: 'image' | 'video' | 'audio'
  ) =>
    invoke<ImportedMediaResponse>('import_project_media_from_rel', {
      projectId,
      sourceRelPath,
      kind
    }),
  probeProjectAudio: (relPath: string) =>
    invoke<ProbedAudioInfo>('probe_project_audio', { relPath }),
  importSourceClip: (projectId: string, sourcePath: string) =>
    invoke<DirectorSourceClip>('import_source_clip', { projectId, sourcePath }),
  importSourceClipFromRel: (projectId: string, sourceRelPath: string) =>
    invoke<DirectorSourceClip>('import_source_clip_from_rel', { projectId, sourceRelPath }),
  listHistoryAssets: (limit?: number) =>
    invoke<HistoryAssetItem[]>('list_history_assets', { limit: limit ?? 120 }),
  saveShotMaskPng: (projectId: string, pngBytes: number[]) =>
    invoke<string>('save_shot_mask_png', { projectId, pngBytes }),
  removeProjectFile: (projectId: string, relPath: string) =>
    invoke<void>('remove_project_file', { projectId, relPath }),
  deleteShotTake: (projectId: string, shotId: string, takeId: string) =>
    invoke<DirectorProject>('delete_shot_take', { projectId, shotId, takeId }),

  captureVideoFrame: (projectId: string, videoRelPath: string, timeSec: number) =>
    invoke<ImportedMediaResponse>('capture_video_frame', { projectId, videoRelPath, timeSec }),
  extractVideoAudio: (projectId: string, videoRelPath: string) =>
    invoke<ImportedMediaResponse>('extract_video_audio', { projectId, videoRelPath }),
  detectVideoScenes: (videoRelPath: string, threshold?: number, minSceneSec?: number) =>
    invoke<DetectShotsResponse>('detect_video_scenes', {
      videoRelPath,
      threshold: threshold ?? null,
      minSceneSec: minSceneSec ?? null
    }),

  exportProjectMovie: (
    projectId: string,
    outPath?: string,
    scaleMode?: 'native' | 'canvas' | '1080p' | '2x',
    muteAudio?: boolean
  ) =>
    invoke<string>('export_project_movie', {
      projectId,
      outPath: outPath || null,
      scaleMode: scaleMode || null,
      muteAudio: muteAudio ?? false
    }),
  exportProjectPack: (projectId: string, outZipPath: string) =>
    invoke<string>('export_project_pack', { projectId, outZipPath }),
  importProjectPack: (zipPath: string) => invoke<DirectorProject>('import_project_pack', { zipPath }),

  runDirectorShot: (projectId: string, shotId: string) =>
    invoke<DirectorProject>('run_director_shot', { projectId, shotId }),
  runDirectorBatch: (projectId: string, shotIds: string[]) =>
    invoke<DirectorProject>('run_director_batch', { projectId, shotIds }),
  cancelRenderJobs: () => invoke<void>('cancel_render_jobs'),
  upscaleShotTake: (projectId: string, shotId: string, takeId: string, upscaler: string) =>
    invoke<DirectorProject>('upscale_shot_take', { projectId, shotId, takeId, upscaler }),
  generateWorkshopImage: (request: WorkshopImageRequest) =>
    invoke<WorkshopImageResponse>('generate_workshop_image', { request }),

  createRefmod: (name: string, refRelPaths: string[], description?: string) =>
    invoke<string>('create_refmod', { name, refRelPaths, description: description || null }),
  listRefmods: () => invoke<string[]>('list_refmods'),

  listModelPacks: () => invoke<ModelPackInfo[]>('list_model_packs'),
  downloadModelPack: (packId: string) => invoke<void>('download_model_pack', { packId }),
  cancelModelDownload: (packId: string) => invoke<void>('cancel_model_download', { packId }),
  deleteModelFile: (destRel: string) => invoke<void>('delete_model_file', { destRel }),
  getModelsStorageSummary: () => invoke<ModelsStorageSummary>('get_models_storage_summary'),
  readLicenseNotices: () => invoke<LicenseBundle>('read_license_notices'),
  openExternalUrl: async (url: string) => {
    try {
      await openUrl(url)
    } catch {
      window.open(url, '_blank', 'noopener,noreferrer')
    }
  },

  onJobProgress: (cb: (ev: JobProgressEvent) => void): Promise<UnlistenFn> =>
    listen<JobProgressEvent>('tela://job-progress', (e) => cb(e.payload)),
  onDownloadProgress: (cb: (ev: DownloadProgressEvent) => void): Promise<UnlistenFn> =>
    listen<DownloadProgressEvent>('tela://download-progress', (e) => cb(e.payload)),
  onProjectsChanged: (
    cb: (ev: { projectId?: string | null; source?: string; ts?: number }) => void
  ): Promise<UnlistenFn> =>
    listen<{ projectId?: string | null; source?: string; ts?: number }>(
      'tela://projects-changed',
      (e) => cb(e.payload)
    ),

  pickMediaFiles: async (kind: 'image' | 'video' | 'audio', multiple = true): Promise<string[]> => {
    const filters =
      kind === 'image'
        ? [{ name: '图片', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp'] }]
        : kind === 'video'
          ? [{ name: '视频', extensions: ['mp4', 'mov', 'mkv', 'webm', 'avi'] }]
          : [{ name: '音频', extensions: ['wav', 'mp3', 'flac', 'aac', 'm4a', 'ogg'] }]
    const res = await open({ multiple, filters })
    if (!res) return []
    return Array.isArray(res) ? res : [res]
  },

  pickFolder: async (title = '选择目录'): Promise<string | null> => {
    const res = await open({ directory: true, multiple: false, title })
    return typeof res === 'string' ? res : null
  },

  pickPackZipToImport: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      title: '导入导演工程包',
      filters: [{ name: '导演工程包', extensions: ['zip'] }]
    })
    return typeof res === 'string' ? res : null
  },

  pickExportMoviePath: async (defaultName: string): Promise<string | null> => {
    return save({
      title: '导出完整影片',
      defaultPath: `${defaultName}.mp4`,
      filters: [{ name: 'MP4 视频', extensions: ['mp4'] }]
    })
  },

  pickExportPackPath: async (defaultName: string): Promise<string | null> => {
    return save({
      title: '导出导演工程包',
      defaultPath: `${defaultName}.mmxpack.zip`,
      filters: [{ name: '工程包', extensions: ['zip'] }]
    })
  },

  openLocalPath: (path: string) => invoke<void>('open_path_in_os', { path }),
  revealLocalPath: (path: string) => invoke<void>('reveal_path_in_os', { path }),
  revealProjectFile: (relPath: string) => invoke<void>('reveal_project_file', { relPath }),

  listQuickOutputs: () => invoke<QuickOutputItem[]>('list_quick_outputs'),
  deleteQuickOutput: (itemId: string) => invoke<void>('delete_quick_output', { itemId }),
  quickRunVideo: (request: QuickVideoRequest) =>
    invoke<QuickOutputItem>('quick_run_video', { request }),
  quickRunImage: (request: QuickImageRequest) =>
    invoke<QuickOutputItem>('quick_run_image', { request }),
  quickUpscaleVideo: (sourcePath: string, upscaler: string) =>
    invoke<QuickOutputItem>('quick_upscale_video', { sourcePath, upscaler }),
  promoteQuickToProject: (itemId: string) =>
    invoke<DirectorProject>('promote_quick_to_project', { itemId })
}
