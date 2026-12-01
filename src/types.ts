export type StorageMode = 'portable' | 'appdata';

export interface StorageInfo {
  mode: StorageMode;
  baseDir: string;
  configFile: string;
  manifestFile: string;
  webviewDataDir: string;
  resolvedOutputDir: string;
  isFirstRun: boolean;
}

export interface AppConfig {
  baseUrl: string;
  tenantCode: string;
  startDate: string;
  endDate?: string | null;
  outputDir: string;
  loginUrl?: string | null;
  theme: 'system' | 'light' | 'dark';
  sidebarCollapsed?: boolean;
  concurrency: number;
  [key: string]: unknown;
}

export interface AuthStatus {
  state: 'unknown' | 'checking' | 'logged_in' | 'logged_out' | 'logging_in';
  loggedIn: boolean;
  message: string;
  accountHint?: string | null;
  checkedAt?: string | null;
}

export interface BootstrapInfo {
  storage: StorageInfo;
  config: AppConfig;
  authStatus: AuthStatus;
  today: string;
  appVersion: string;
}

export interface CourseSession {
  subId: string;
  courseTitle: string;
  subTitle: string;
  courseDate: string;
  subStatus: string;
  startSec?: number | null;
  exportStatus: 'exported' | 'pending' | 'missing_file' | 'empty_last_time';
  exportedFile?: string | null;
  exportedAt?: string | null;
}

export interface SyncStats {
  scannedDays: number;
  totalDays: number;
  courseCount: number;
  writtenCount: number;
  unchangedCount: number;
  emptyCount: number;
  failedCount: number;
}

export interface SyncProgressPayload {
  running: boolean;
  phase: 'idle' | 'auth' | 'scanning' | 'exporting' | 'done' | 'cancelled' | 'error';
  current: number;
  total: number;
  message: string;
  stats: SyncStats;
}

export interface SyncLogPayload {
  time: string;
  level: 'info' | 'success' | 'warn' | 'error';
  message: string;
}

export interface ExportedFileEntry {
  relativePath: string;
  courseTitle: string;
  fileName: string;
  size: number;
  updatedAt: string;
  subId?: string | null;
  courseDate?: string | null;
}

export interface TranscriptLine {
  timestamp: string;
  seconds: number;
  text: string;
}

export interface TranscriptDocument {
  relativePath: string;
  fullPath: string;
  courseTitle: string;
  subTitle: string;
  courseDate: string;
  subId: string;
  rawContent: string;
  lines: TranscriptLine[];
}

export type NavTab = 'sync' | 'courses' | 'reader' | 'settings';
