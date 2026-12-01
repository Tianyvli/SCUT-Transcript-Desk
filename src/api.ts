import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open, save } from '@tauri-apps/plugin-dialog';
import type {
  AppConfig,
  AuthStatus,
  BootstrapInfo,
  CourseSession,
  ExportedFileEntry,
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
  listExportedFiles: () => invoke<ExportedFileEntry[]>('list_exported_files'),
  readTranscript: (relativePath: string) =>
    invoke<TranscriptDocument>('read_transcript', { relativePath }),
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

  pickSaveFile: async (defaultPath: string, extension: 'md' | 'txt') => {
    return save({
      defaultPath,
      title: extension === 'md' ? '导出为 Markdown' : '导出为纯文本',
      filters: [
        extension === 'md'
          ? { name: 'Markdown 文档', extensions: ['md'] }
          : { name: '纯文本文档', extensions: ['txt'] }
      ]
    });
  },

  onAuthStatusChanged: (handler: (status: AuthStatus) => void): Promise<UnlistenFn> =>
    listen<AuthStatus>('auth-status-changed', (e) => handler(e.payload)),

  onSyncProgress: (handler: (progress: SyncProgressPayload) => void): Promise<UnlistenFn> =>
    listen<SyncProgressPayload>('sync-progress', (e) => handler(e.payload)),

  onSyncLog: (handler: (log: SyncLogPayload) => void): Promise<UnlistenFn> =>
    listen<SyncLogPayload>('sync-log', (e) => handler(e.payload))
};
