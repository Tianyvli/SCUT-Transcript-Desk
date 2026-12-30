import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open, save } from '@tauri-apps/plugin-dialog';
import type {
  AppConfig,
  AsrEnvironmentStatus,
  AsrProgressPayload,
  AuthStatus,
  BootstrapInfo,
  CourseSession,
  DownloadProgressPayload,
  ExportedFileEntry,
  MergePdfResult,
  PptProgressPayload,
  SyncLogPayload,
  SyncProgressPayload,
  TranscriptDocument
} from './types';

export const api = {
  getBootstrapInfo: () => invoke<BootstrapInfo>('get_bootstrap_info'),
  saveConfig: (config: AppConfig) => invoke<BootstrapInfo>('save_config', { config }),
  checkAuth: (silentRefresh = false) => invoke<AuthStatus>('check_auth', { silentRefresh }),
  startLogin: (switchAccount = false) => invoke<AuthStatus>('start_login', { switchAccount }),
  logout: () => invoke<AuthStatus>('logout'),
  getCachedCourses: () => invoke<CourseSession[]>('get_cached_courses'),
  scanCourses: (startDate: string, endDate?: string | null) =>
    invoke<CourseSession[]>('scan_courses', { startDate, endDate: endDate || null }),
  startSync: (startDate: string, endDate?: string | null) =>
    invoke<void>('start_sync', { startDate, endDate: endDate || null }),
  exportSelected: (sessions: CourseSession[], forceOverwrite = false) =>
    invoke<void>('export_selected', { sessions, forceOverwrite }),
  cancelTask: () => invoke<void>('cancel_task'),

  // ASR & asset management
  getAsrEnvStatus: () => invoke<AsrEnvironmentStatus>('get_asr_env_status'),
  downloadAsrAsset: (asset: string) => invoke<void>('download_asr_asset', { asset }),
  cancelAsrDownload: () => invoke<void>('cancel_asr_download'),
  transcribeSessions: (sessions: CourseSession[]) =>
    invoke<void>('transcribe_sessions', { sessions }),
  transcribeLocalFile: (params: {
    filePath: string;
    courseTitle: string;
    courseDate: string;
    subTitle: string;
  }) => invoke<void>('transcribe_local_file', params),

  // Classroom PPT -> PDF export & merge
  exportPptSessions: (sessions: CourseSession[], mode: 'platform' | 'video_fallback' = 'platform') =>
    invoke<void>('export_ppt_sessions', { sessions, mode }),
  mergeCoursePptPdfs: (params: {
    courseTitle: string;
    items: { relativePath: string; chapterLabel: string }[];
    targetPath: string;
  }) => invoke<MergePdfResult>('merge_course_ppt_pdfs', params),
  openExportedPdf: (relativePath: string) =>
    invoke<void>('open_exported_pdf', { relativePath }),

  listExportedFiles: () => invoke<ExportedFileEntry[]>('list_exported_files'),
  readTranscript: (relativePath: string) =>
    invoke<TranscriptDocument>('read_transcript', { relativePath }),
  readTranscriptsBatch: (relativePaths: string[]) =>
    invoke<TranscriptDocument[]>('read_transcripts_batch', { relativePaths }),
  saveTextFile: (targetPath: string, content: string) =>
    invoke<void>('save_text_file', { targetPath, content }),
  revealInExplorer: (relativePath?: string | null) =>
    invoke<void>('reveal_in_explorer', { relativePath: relativePath || null }),
  openDataFolder: () => invoke<void>('open_data_folder'),

  pickDirectory: async (defaultPath?: string) => {
    const selected = await open({
      directory: true,
      multiple: false,
      defaultPath,
      title: '选择转写文件输出目录'
    });
    return typeof selected === 'string' ? selected : null;
  },

  pickFile: async (
    title: string,
    filterName: string,
    extensions: string[],
    defaultPath?: string
  ) => {
    const selected = await open({
      directory: false,
      multiple: false,
      defaultPath,
      title,
      filters: [{ name: filterName, extensions }]
    });
    return typeof selected === 'string' ? selected : null;
  },

  pickSaveFile: async (defaultPath: string, extension: 'md' | 'txt' | 'pdf') => {
    const title =
      extension === 'md'
        ? '导出为 Markdown'
        : extension === 'pdf'
          ? '保存合并 PPT PDF'
          : '导出为纯文本';
    const filter =
      extension === 'md'
        ? { name: 'Markdown 文档', extensions: ['md'] }
        : extension === 'pdf'
          ? { name: 'PDF 文档', extensions: ['pdf'] }
          : { name: '纯文本文档', extensions: ['txt'] };
    return save({
      defaultPath,
      title,
      filters: [filter]
    });
  },

  onAuthStatusChanged: (handler: (status: AuthStatus) => void): Promise<UnlistenFn> =>
    listen<AuthStatus>('auth-status-changed', (e) => handler(e.payload)),

  onSyncProgress: (handler: (progress: SyncProgressPayload) => void): Promise<UnlistenFn> =>
    listen<SyncProgressPayload>('sync-progress', (e) => handler(e.payload)),

  onSyncLog: (handler: (log: SyncLogPayload) => void): Promise<UnlistenFn> =>
    listen<SyncLogPayload>('sync-log', (e) => handler(e.payload)),

  onAsrProgress: (handler: (progress: AsrProgressPayload) => void): Promise<UnlistenFn> =>
    listen<AsrProgressPayload>('asr-progress', (e) => handler(e.payload)),

  onAsrDownloadProgress: (
    handler: (progress: DownloadProgressPayload) => void
  ): Promise<UnlistenFn> =>
    listen<DownloadProgressPayload>('asr-download-progress', (e) => handler(e.payload)),

  onPptProgress: (handler: (progress: PptProgressPayload) => void): Promise<UnlistenFn> =>
    listen<PptProgressPayload>('ppt-progress', (e) => handler(e.payload))
};
