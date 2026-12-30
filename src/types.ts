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

export interface AsrConfig {
  engine: 'local' | 'cloud';
  ffmpegPath?: string | null;
  whisperCliPath?: string | null;
  localModelId: string;
  localModelPath?: string | null;
  useGpu: boolean;
  asrConcurrency: number;
  language: string;
  initialPrompt: string;
  cloudProvider: string;
  cloudBaseUrl: string;
  cloudApiKey: string;
  cloudModel: string;
  cloudChunkSeconds: number;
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
  asr: AsrConfig;
  pptGlobalDedup?: boolean;
  pptVideoIntervalSecs?: number;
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
  courseId?: string | null;
  courseTitle: string;
  subTitle: string;
  courseDate: string;
  subStatus: string;
  startSec?: number | null;
  exportStatus: 'exported' | 'ai_exported' | 'pending' | 'missing_file' | 'empty_last_time';
  exportedFile?: string | null;
  exportedAt?: string | null;
  source?: string | null;
  pptStatus?: 'none' | 'exported' | 'video_exported' | 'empty_last_time' | 'missing_file';
  pptFile?: string | null;
  pptPageCount?: number | null;
  pptExportedAt?: string | null;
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

export interface AsrEnvironmentStatus {
  ffmpegReady: boolean;
  ffmpegPath?: string | null;
  whisperReady: boolean;
  whisperPath?: string | null;
  whisperVulkan: boolean;
  modelReady: boolean;
  modelId: string;
  modelPath?: string | null;
  modelSizeBytes?: number | null;
  cloudReady: boolean;
  toolsDir: string;
  modelsDir: string;
}

export interface AsrWorkerStatus {
  itemIndex: number;
  title: string;
  stage: string;
  percent: number;
  message: string;
}

export interface AsrProgressPayload {
  running: boolean;
  stage:
    | 'idle'
    | 'auth'
    | 'replay'
    | 'audio'
    | 'transcribing'
    | 'saving'
    | 'done'
    | 'cancelled'
    | 'error';
  itemIndex: number;
  itemTotal: number;
  currentTitle: string;
  percent: number;
  message: string;
  prefetchTitle?: string | null;
  prefetchMessage?: string | null;
  activeWorkers?: AsrWorkerStatus[];
  completedCount?: number;
  failedCount?: number;
  failures?: string[];
}

export interface DownloadProgressPayload {
  asset: string;
  running: boolean;
  downloaded: number;
  total: number;
  percent: number;
  stage: 'downloading' | 'extracting' | 'done' | 'cancelled' | 'error';
  message: string;
}

export interface PptProgressPayload {
  running: boolean;
  stage:
    | 'idle'
    | 'auth'
    | 'fetching'
    | 'downloading'
    | 'extracting'
    | 'dedup'
    | 'building'
    | 'done'
    | 'cancelled'
    | 'error';
  mode: 'platform' | 'video_fallback';
  itemIndex: number;
  itemTotal: number;
  currentTitle: string;
  percent: number;
  message: string;
  completedCount?: number;
  skippedCount?: number;
  failedCount?: number;
  failures?: string[];
}

export interface MergePdfResult {
  outputPath: string;
  sessionCount: number;
  pageCount: number;
  sizeBytes: number;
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
