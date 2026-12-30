import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cloud,
  Cpu,
  Download,
  Eye,
  EyeOff,
  FolderOpen,
  HardDrive,
  RefreshCw,
  RotateCcw,
  Save,
  Sparkles,
  X
} from 'lucide-react';
import { useEffect, useState } from 'react';
import { api } from '../api';
import type {
  AppConfig,
  AsrConfig,
  AsrEnvironmentStatus,
  DownloadProgressPayload,
  StorageInfo
} from '../types';
import { formatBytes } from '../utils/format';

interface SettingsViewProps {
  config: AppConfig;
  storage: StorageInfo;
  asrEnv: AsrEnvironmentStatus | null;
  downloadProgress: DownloadProgressPayload | null;
  taskRunning: boolean;
  onSaveConfig: (next: AppConfig) => Promise<void>;
  onRefreshAsrEnv: () => Promise<void>;
  onDownloadAsset: (asset: string) => void;
  onCancelDownload: () => void;
  onPickOutputDir: () => Promise<string | null>;
  onOpenOutputDir: () => void;
  onOpenDataFolder: () => void;
}

const DEFAULT_PROMPT =
  '以下是华南理工大学课堂讲授内容，请使用简体中文和规范标点符号，保留专业英文术语。';

const MODEL_OPTIONS = [
  {
    id: 'belle-large-v3-zh-punct-q8_0',
    label: 'BELLE 中文带标点 · Large V3 Q8_0（推荐 · 1.54 GB · 中文高精度）'
  },
  {
    id: 'belle-large-v3-zh-punct-q5_0',
    label: 'BELLE 中文带标点 · Large V3 Q5_0（1.03 GB · 中文均衡）'
  },
  {
    id: 'large-v3-turbo-q5_0',
    label: 'Whisper Large V3 Turbo · Q5_0（极速 · 547 MB）'
  },
  {
    id: 'large-v3-q5_0',
    label: 'Whisper Large V3 原版 · Q5_0（1.03 GB · 纯英文/多语种强）'
  },
  {
    id: 'medium-q5_0',
    label: 'Whisper Medium · Q5_0（539 MB）'
  },
  {
    id: 'small-q5_1',
    label: 'Whisper Small · Q5_1（轻量 · 190 MB · 纯 CPU 友好）'
  }
] as const;

const CLOUD_PRESETS = [
  {
    id: 'siliconflow',
    label: '硅基流动',
    baseUrl: 'https://api.siliconflow.cn/v1',
    model: 'FunAudioLLM/SenseVoiceSmall',
    hint: '国内直连低价，SenseVoiceSmall 中文课堂识别速度快、成本极低。'
  },
  {
    id: 'groq',
    label: 'Groq',
    baseUrl: 'https://api.groq.com/openai/v1',
    model: 'whisper-large-v3-turbo',
    hint: 'LPU 极速推理（1 小时课约数秒完成），支持 Whisper Large V3 Turbo。'
  },
  {
    id: 'openai',
    label: 'OpenAI',
    baseUrl: 'https://api.openai.com/v1',
    model: 'whisper-1',
    hint: '标准 OpenAI Audio Transcriptions 接口。'
  },
  {
    id: 'custom',
    label: '自定义',
    baseUrl: '',
    model: '',
    hint: '兼容任意 OpenAI /audio/transcriptions 协议的第三方或自建中转服务。'
  }
] as const;

export function SettingsView({
  config,
  storage,
  asrEnv,
  downloadProgress,
  taskRunning,
  onSaveConfig,
  onRefreshAsrEnv,
  onDownloadAsset,
  onCancelDownload,
  onPickOutputDir,
  onOpenOutputDir,
  onOpenDataFolder
}: SettingsViewProps) {
  const [draft, setDraft] = useState<AppConfig>(config);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [showApiKey, setShowApiKey] = useState(false);
  const [saving, setSaving] = useState(false);
  const [refreshingEnv, setRefreshingEnv] = useState(false);

  useEffect(() => {
    setDraft(config);
  }, [config]);

  const downloading = Boolean(downloadProgress?.running);

  const patchAsr = (patch: Partial<AsrConfig>, autoSave = false) => {
    const next: AppConfig = {
      ...draft,
      asr: { ...draft.asr, ...patch }
    };
    setDraft(next);
    if (autoSave) {
      onSaveConfig(next);
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveConfig(draft);
    } finally {
      setSaving(false);
    }
  };

  const handleBrowseOutput = async () => {
    const picked = await onPickOutputDir();
    if (picked) {
      const next = { ...draft, outputDir: picked };
      setDraft(next);
      await onSaveConfig(next);
    }
  };

  const handleTheme = async (theme: AppConfig['theme']) => {
    const next = { ...draft, theme };
    setDraft(next);
    await onSaveConfig(next);
  };

  const handlePickFfmpeg = async () => {
    const picked = await api.pickFile('选择 ffmpeg.exe', '可执行文件', ['exe'], asrEnv?.toolsDir);
    if (picked) patchAsr({ ffmpegPath: picked }, true);
  };

  const handlePickWhisper = async () => {
    const picked = await api.pickFile(
      '选择 whisper-cli.exe',
      '可执行文件',
      ['exe'],
      asrEnv?.toolsDir
    );
    if (picked) patchAsr({ whisperCliPath: picked }, true);
  };

  const handlePickModel = async () => {
    const picked = await api.pickFile(
      '选择 ggml Whisper 模型文件 (.bin)',
      'Whisper 模型',
      ['bin'],
      asrEnv?.modelsDir
    );
    if (picked) patchAsr({ localModelPath: picked }, true);
  };

  const handleSelectCloudPreset = (presetId: string) => {
    const found = CLOUD_PRESETS.find((p) => p.id === presetId);
    if (!found) return;
    if (presetId === 'custom') {
      patchAsr({ cloudProvider: 'custom' }, true);
    } else {
      patchAsr(
        {
          cloudProvider: presetId,
          cloudBaseUrl: found.baseUrl,
          cloudModel: found.model
        },
        true
      );
    }
  };

  const handleRefreshEnvClick = async () => {
    setRefreshingEnv(true);
    try {
      await onRefreshAsrEnv();
    } finally {
      setRefreshingEnv(false);
    }
  };

  const asrReady = asrEnv
    ? draft.asr.engine === 'cloud'
      ? asrEnv.ffmpegReady && asrEnv.cloudReady
      : asrEnv.ffmpegReady && asrEnv.whisperReady && asrEnv.modelReady
    : false;

  const activePreset = CLOUD_PRESETS.find((p) => p.id === draft.asr.cloudProvider);

  return (
    <div className="view-shell">
      <header className="view-header">
        <div>
          <h1>设置</h1>
          <p className="view-subtitle">外观偏好、语音识别引擎与模型、输出目录及平台参数。</p>
        </div>
        <div className="header-actions">
          <button
            type="button"
            className="btn primary"
            disabled={saving || taskRunning}
            onClick={handleSave}
          >
            <Save size={14.5} />
            <span>{saving ? '保存中...' : '保存更改'}</span>
          </button>
        </div>
      </header>

      <div className="view-body">
        <div className="settings-container">
          <div className="group-section">
            <div className="group-caption">外观</div>
            <section className="apple-group">
              <div className="apple-row appearance-row">
                <div className="row-label-col">
                  <strong>主题模式</strong>
                  <span>选择软件界面的浅色或深色呈现方式</span>
                </div>
                <div className="appearance-picker" role="radiogroup" aria-label="外观主题">
                  {(
                    [
                      { id: 'light', label: '浅色' },
                      { id: 'dark', label: '深色' },
                      { id: 'system', label: '自动' }
                    ] as const
                  ).map((opt) => {
                    const selected = draft.theme === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        role="radio"
                        aria-checked={selected}
                        className={`appearance-card ${selected ? 'active' : ''}`}
                        onClick={() => handleTheme(opt.id)}
                      >
                        <div className={`appearance-thumb thumb-${opt.id}`} aria-hidden="true">
                          <span className="thumb-dots" />
                          <span className="thumb-sidebar" />
                          <span className="thumb-card" />
                        </div>
                        <span className="appearance-label">{opt.label}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            </section>
          </div>

          <div className="group-section">
            <div className="group-caption-row">
              <div className="caption-with-badge">
                <span className="group-caption">语音识别（AI 转写）</span>
                <span className={`env-badge ${asrReady ? 'ready' : 'pending'}`}>
                  {asrReady ? (
                    <>
                      <CheckCircle2 size={11.5} />
                      {draft.asr.engine === 'cloud'
                        ? '云端就绪'
                        : asrEnv?.whisperVulkan && draft.asr.useGpu
                          ? '本机就绪 · Vulkan GPU'
                          : '本机就绪 · CPU'}
                    </>
                  ) : (
                    <>需补全组件</>
                  )}
                </span>
              </div>
              <button
                type="button"
                className="link-btn"
                disabled={refreshingEnv}
                onClick={handleRefreshEnvClick}
              >
                <RefreshCw size={12.5} className={refreshingEnv ? 'spin' : ''} />
                <span>重新检测</span>
              </button>
            </div>

            <section className="apple-group">
              <div className="apple-row kv-row">
                <div className="row-label-col">
                  <strong>识别引擎</strong>
                  <span>为平台“暂无转写”的回放或本地音视频生成带时间戳的课堂讲义</span>
                </div>
                <div className="segmented" role="group" aria-label="语音识别引擎">
                  <button
                    type="button"
                    className={draft.asr.engine === 'local' ? 'active' : ''}
                    disabled={taskRunning}
                    onClick={() => patchAsr({ engine: 'local' }, true)}
                  >
                    <Cpu size={13} />
                    <span>本机离线 (whisper.cpp)</span>
                  </button>
                  <button
                    type="button"
                    className={draft.asr.engine === 'cloud' ? 'active' : ''}
                    disabled={taskRunning}
                    onClick={() => patchAsr({ engine: 'cloud' }, true)}
                  >
                    <Cloud size={13} />
                    <span>云端 API</span>
                  </button>
                </div>
              </div>

              <div className="apple-row asr-asset-row">
                <div className="row-label-col">
                  <div className="asset-title-line">
                    <strong>音频提取器 (ffmpeg)</strong>
                    <span className={`mini-pill ${asrEnv?.ffmpegReady ? 'ok' : 'warn'}`}>
                      {asrEnv?.ffmpegReady ? '已就绪' : '未安装'}
                    </span>
                  </div>
                  <span className="asset-path-line" title={asrEnv?.ffmpegPath || ''}>
                    {asrEnv?.ffmpegPath
                      ? asrEnv.ffmpegPath
                      : '用于直接从回放流提取轻量音频并自动清理临时文件，约 114 MB'}
                  </span>
                </div>
                <div className="asset-actions">
                  <button
                    type="button"
                    className="btn-xs secondary"
                    disabled={downloading || taskRunning}
                    onClick={() => onDownloadAsset('ffmpeg')}
                  >
                    <Download size={12.5} />
                    <span>{asrEnv?.ffmpegReady ? '重下' : '一键下载'}</span>
                  </button>
                  <button
                    type="button"
                    className="btn-xs ghost"
                    disabled={taskRunning}
                    onClick={handlePickFfmpeg}
                  >
                    选取文件
                  </button>
                </div>
              </div>

              {draft.asr.engine === 'local' ? (
                <>
                  <div className="apple-row asr-asset-row">
                    <div className="row-label-col">
                      <div className="asset-title-line">
                        <strong>whisper.cpp 推理引擎</strong>
                        <span className={`mini-pill ${asrEnv?.whisperReady ? 'ok' : 'warn'}`}>
                          {asrEnv?.whisperReady
                            ? asrEnv.whisperVulkan
                              ? '已就绪 · Vulkan GPU'
                              : '已就绪 · CPU'
                            : '未安装'}
                        </span>
                      </div>
                      <span className="asset-path-line" title={asrEnv?.whisperPath || ''}>
                        {asrEnv?.whisperPath
                          ? asrEnv.whisperPath
                          : '支持 AMD / NVIDIA / Intel 显卡 Vulkan 加速（~18 MB）或通用 CPU 版（~9 MB）'}
                      </span>
                    </div>
                    <div className="asset-actions">
                      <button
                        type="button"
                        className="btn-xs secondary"
                        disabled={downloading || taskRunning}
                        title="推荐有独立显卡（AMD / NVIDIA / Intel）的电脑下载，提速 5–15 倍"
                        onClick={() => onDownloadAsset('whisper_vulkan')}
                      >
                        <Sparkles size={12.5} />
                        <span>Vulkan GPU 版</span>
                      </button>
                      <button
                        type="button"
                        className="btn-xs ghost"
                        disabled={downloading || taskRunning}
                        title="无独显或老旧核显电脑可选通用 CPU 版"
                        onClick={() => onDownloadAsset('whisper_cpu')}
                      >
                        CPU 版
                      </button>
                      <button
                        type="button"
                        className="btn-xs ghost"
                        disabled={taskRunning}
                        onClick={handlePickWhisper}
                      >
                        选取
                      </button>
                    </div>
                  </div>

                  <div className="apple-row stack-row">
                    <div className="row-head-inline">
                      <div className="asset-title-line">
                        <label htmlFor="asrModelSelect">本地语音识别模型 (.bin)</label>
                        <span className={`mini-pill ${asrEnv?.modelReady ? 'ok' : 'warn'}`}>
                          {asrEnv?.modelReady
                            ? `已就绪${asrEnv.modelSizeBytes ? ` · ${formatBytes(asrEnv.modelSizeBytes)}` : ''}`
                            : '未下载'}
                        </span>
                      </div>
                      {draft.asr.localModelPath && (
                        <button
                          type="button"
                          className="link-btn muted"
                          onClick={() => patchAsr({ localModelPath: null }, true)}
                        >
                          恢复自动定位
                        </button>
                      )}
                    </div>
                    <div className="input-with-actions">
                      <select
                        id="asrModelSelect"
                        className="apple-select"
                        value={draft.asr.localModelId}
                        disabled={downloading || taskRunning}
                        onChange={(e) =>
                          patchAsr({ localModelId: e.target.value, localModelPath: null }, true)
                        }
                      >
                        {MODEL_OPTIONS.map((m) => (
                          <option key={m.id} value={m.id}>
                            {m.label}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        className="btn secondary"
                        disabled={downloading || taskRunning}
                        onClick={() => onDownloadAsset(`model:${draft.asr.localModelId}`)}
                      >
                        <Download size={14} />
                        <span>{asrEnv?.modelReady ? '重下' : '一键下载'}</span>
                      </button>
                      <button
                        type="button"
                        className="btn secondary"
                        disabled={taskRunning}
                        onClick={handlePickModel}
                      >
                        选取 .bin
                      </button>
                    </div>
                    <p className="field-hint">
                      {asrEnv?.modelPath
                        ? `当前模型文件：${asrEnv.modelPath}`
                        : `默认保存于 ${asrEnv?.modelsDir ?? 'models/'}，外部独立存放，不增大便携主程序体积。`}
                    </p>
                  </div>

                  <div className="apple-row kv-row">
                    <div className="row-label-col">
                      <label htmlFor="asrGpuToggle">启用 Vulkan GPU 硬件加速</label>
                      <span>使用独立显卡/核显显著加速转写；若遇驱动兼容问题可关闭并自动回退 CPU</span>
                    </div>
                    <label className="apple-switch">
                      <input
                        id="asrGpuToggle"
                        type="checkbox"
                        checked={draft.asr.useGpu}
                        disabled={taskRunning}
                        onChange={(e) => patchAsr({ useGpu: e.target.checked }, true)}
                      />
                      <span className="switch-track" />
                    </label>
                  </div>
                </>
              ) : (
                <>
                  <div className="apple-row kv-row">
                    <div className="row-label-col">
                      <strong>云端服务商预设</strong>
                      <span>{activePreset?.hint || '兼容 OpenAI /audio/transcriptions 标准接口'}</span>
                    </div>
                    <div className="segmented compact" role="group" aria-label="云端语音服务商">
                      {CLOUD_PRESETS.map((preset) => (
                        <button
                          key={preset.id}
                          type="button"
                          className={draft.asr.cloudProvider === preset.id ? 'active' : ''}
                          disabled={taskRunning}
                          onClick={() => handleSelectCloudPreset(preset.id)}
                        >
                          {preset.label}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="apple-row stack-row">
                    <label htmlFor="cloudApiKey">API Key</label>
                    <div className="input-with-actions">
                      <input
                        id="cloudApiKey"
                        type={showApiKey ? 'text' : 'password'}
                        placeholder="sk-..."
                        value={draft.asr.cloudApiKey}
                        onChange={(e) => patchAsr({ cloudApiKey: e.target.value })}
                        spellCheck={false}
                      />
                      <button
                        type="button"
                        className="btn secondary"
                        title={showApiKey ? '隐藏密钥' : '显示密钥'}
                        onClick={() => setShowApiKey((v) => !v)}
                      >
                        {showApiKey ? <EyeOff size={14} /> : <Eye size={14} />}
                      </button>
                    </div>
                    <p className="field-hint">
                      仅保存在本机 <code>config.json</code>，点击右上角“保存更改”生效。
                    </p>
                  </div>

                  <div className="apple-row stack-row">
                    <div className="form-grid-2">
                      <div className="form-row">
                        <label htmlFor="cloudBaseUrl">API Base URL</label>
                        <input
                          id="cloudBaseUrl"
                          type="text"
                          placeholder="https://api.siliconflow.cn/v1"
                          value={draft.asr.cloudBaseUrl}
                          onChange={(e) => patchAsr({ cloudBaseUrl: e.target.value })}
                          spellCheck={false}
                        />
                      </div>
                      <div className="form-row">
                        <label htmlFor="cloudModel">识别模型名称</label>
                        <input
                          id="cloudModel"
                          type="text"
                          placeholder="FunAudioLLM/SenseVoiceSmall"
                          value={draft.asr.cloudModel}
                          onChange={(e) => patchAsr({ cloudModel: e.target.value })}
                          spellCheck={false}
                        />
                      </div>
                    </div>
                  </div>

                  <div className="apple-row kv-row">
                    <div className="row-label-col">
                      <strong>长音频自动切片时长</strong>
                      <span>自动压缩为 16kHz 单声道 32kbps MP3 分段上传并无缝拼接时间戳</span>
                    </div>
                    <div className="segmented compact">
                      {[
                        { sec: 300, label: '5 分钟' },
                        { sec: 600, label: '10 分钟' },
                        { sec: 900, label: '15 分钟' }
                      ].map((opt) => (
                        <button
                          key={opt.sec}
                          type="button"
                          className={draft.asr.cloudChunkSeconds === opt.sec ? 'active' : ''}
                          disabled={taskRunning}
                          onClick={() => patchAsr({ cloudChunkSeconds: opt.sec }, true)}
                        >
                          {opt.label}
                        </button>
                      ))}
                    </div>
                  </div>
                </>
              )}

              {downloadProgress &&
                (downloadProgress.running || downloadProgress.stage === 'error') && (
                  <div className="apple-row download-bar-row">
                    <div className="download-bar-head">
                      <span className="download-bar-msg">
                        {downloadProgress.running ? (
                          <RefreshCw size={13} className="spin" />
                        ) : null}
                        <span>{downloadProgress.message}</span>
                      </span>
                      {downloadProgress.running && (
                        <button
                          type="button"
                          className="btn-xs ghost"
                          onClick={onCancelDownload}
                        >
                          <X size={12} />
                          <span>取消下载</span>
                        </button>
                      )}
                    </div>
                    {downloadProgress.running && (
                      <div className="progress-track">
                        <div
                          className={`progress-fill ${downloadProgress.total === 0 ? 'indeterminate' : ''}`}
                          style={{
                            width:
                              downloadProgress.total > 0
                                ? `${downloadProgress.percent}%`
                                : '35%'
                          }}
                        />
                      </div>
                    )}
                  </div>
                )}

              <div className="apple-row kv-row">
                <div className="row-label-col">
                  <strong>多课并行识别路数</strong>
                  <span>
                    音频始终保持单路顺序下载不挤占带宽；12–16 GB 显卡或云端模式建议 2–3 路并行提速约 2 倍，纯 CPU 建议 1 路
                  </span>
                </div>
                <div className="segmented compact" role="group" aria-label="AI 并行识别路数">
                  {[1, 2, 3, 4].map((n) => (
                    <button
                      key={n}
                      type="button"
                      className={(draft.asr.asrConcurrency || 2) === n ? 'active' : ''}
                      disabled={taskRunning}
                      onClick={() => patchAsr({ asrConcurrency: n }, true)}
                    >
                      {n} 路
                    </button>
                  ))}
                </div>
              </div>

              <div className="apple-row stack-row">
                <div className="row-head-inline">
                  <label htmlFor="asrPrompt">识别引导词 (Prompt)</label>
                  <button
                    type="button"
                    className="link-btn muted"
                    onClick={() => patchAsr({ initialPrompt: DEFAULT_PROMPT })}
                  >
                    <RotateCcw size={12} />
                    <span>恢复默认</span>
                  </button>
                </div>
                <input
                  id="asrPrompt"
                  type="text"
                  value={draft.asr.initialPrompt}
                  onChange={(e) => patchAsr({ initialPrompt: e.target.value })}
                  placeholder={DEFAULT_PROMPT}
                />
                <p className="field-hint">
                  用于引导模型保留课程专业术语与标点（云端支持中英文；本机引擎默认自动简体中文识别，修改后点击右上角“保存更改”）。
                </p>
              </div>
            </section>
          </div>

          <div className="group-section">
            <div className="group-caption">课堂 PPT 导出（PDF）</div>
            <section className="apple-group">
              <div className="apple-row kv-row">
                <div className="row-label-col">
                  <strong>严格全局去重</strong>
                  <span>
                    默认仅合并连续相邻的重复抓拍并保留回翻顺序；开启后整节课相同页面只保留一次，页数更精简
                  </span>
                </div>
                <label className="apple-switch">
                  <input
                    id="pptGlobalDedupToggle"
                    type="checkbox"
                    checked={Boolean(draft.pptGlobalDedup)}
                    disabled={taskRunning}
                    onChange={(e) => {
                      const next = { ...draft, pptGlobalDedup: e.target.checked };
                      setDraft(next);
                      onSaveConfig(next);
                    }}
                  />
                  <span className="switch-track" />
                </label>
              </div>

              <div className="apple-row kv-row">
                <div className="row-label-col">
                  <strong>视频抽帧采样间隔</strong>
                  <span>
                    仅在平台无抓拍、手动点击“抽帧 PPT”时生效；默认导出至 exports/课程名/ppt/
                  </span>
                </div>
                <div className="segmented compact" role="group" aria-label="PPT 视频抽帧采样间隔">
                  {[3, 5, 10].map((sec) => (
                    <button
                      key={sec}
                      type="button"
                      className={(draft.pptVideoIntervalSecs ?? 5) === sec ? 'active' : ''}
                      disabled={taskRunning}
                      onClick={() => {
                        const next = { ...draft, pptVideoIntervalSecs: sec };
                        setDraft(next);
                        onSaveConfig(next);
                      }}
                    >
                      {sec} 秒
                    </button>
                  ))}
                </div>
              </div>
            </section>
          </div>

          <div className="group-section">
            <div className="group-caption">导出与扫描</div>
            <section className="apple-group">
              <div className="apple-row stack-row">
                <div className="row-head-inline">
                  <label htmlFor="settingsOutputDir">默认输出目录</label>
                  <button type="button" className="link-btn" onClick={onOpenOutputDir}>
                    <FolderOpen size={13} />
                    <span>打开文件夹</span>
                  </button>
                </div>
                <div className="input-with-actions">
                  <input
                    id="settingsOutputDir"
                    type="text"
                    value={draft.outputDir}
                    onChange={(e) => setDraft({ ...draft, outputDir: e.target.value })}
                    spellCheck={false}
                  />
                  <button type="button" className="btn secondary" onClick={handleBrowseOutput}>
                    选取...
                  </button>
                </div>
                <p className="field-hint">
                  实际保存至 <code>{storage.resolvedOutputDir}</code>，按课程名称分文件夹，UTF-8 with BOM 编码。
                </p>
              </div>

              <div className="apple-row kv-row">
                <div className="row-label-col">
                  <label htmlFor="settingsStartDate">默认扫描起始日期</label>
                  <span>启动软件后“同步总览”与“课程库”默认从该日期开始拉取</span>
                </div>
                <input
                  id="settingsStartDate"
                  type="date"
                  value={draft.startDate}
                  onChange={(e) => setDraft({ ...draft, startDate: e.target.value })}
                />
              </div>
            </section>
          </div>

          <div className="group-section">
            <div className="group-caption-row">
              <span className="group-caption">存储模式与数据位置</span>
              <button type="button" className="link-btn" onClick={onOpenDataFolder}>
                <FolderOpen size={13} />
                <span>打开数据目录</span>
              </button>
            </div>
            <section className="apple-group">
              <div className="apple-row stack-row">
                <div className="storage-badge-row">
                  <span className="storage-icon-pill">
                    <HardDrive size={14} />
                  </span>
                  <div>
                    <strong>
                      {storage.mode === 'portable' ? '绿色便携模式' : '系统目录模式'}
                    </strong>
                    <p className="field-hint">
                      {storage.mode === 'portable'
                        ? '已自动识别程序同级目录的 config.json，配置、登录态缓存与引擎模型均独立存放在当前文件夹。发给同学只需发送单独的 .exe，不会携带个人数据。'
                        : '单文件独立运行，配置与登录缓存自动保存在系统 AppData，不弄乱桌面。若需便携迁移，在 .exe 同级新建空文件 portable.flag 即可切换。'}
                    </p>
                  </div>
                </div>
              </div>
              <div className="apple-row path-row">
                <span className="path-key">配置文件</span>
                <code className="path-val" title={storage.configFile}>{storage.configFile}</code>
              </div>
              <div className="apple-row path-row">
                <span className="path-key">导出清单</span>
                <code className="path-val" title={storage.manifestFile}>{storage.manifestFile}</code>
              </div>
              <div className="apple-row path-row">
                <span className="path-key">引擎与模型</span>
                <code className="path-val" title={asrEnv?.toolsDir || ''}>
                  {asrEnv ? `${asrEnv.toolsDir}  |  ${asrEnv.modelsDir}` : 'tools/ | models/'}
                </code>
              </div>
              <div className="apple-row path-row">
                <span className="path-key">登录缓存</span>
                <code className="path-val" title={storage.webviewDataDir}>{storage.webviewDataDir}</code>
              </div>
            </section>
          </div>

          <div className="group-section">
            <section className="apple-group">
              <button
                type="button"
                className="apple-row collapse-row"
                onClick={() => setShowAdvanced((v) => !v)}
              >
                <span className="collapse-title">高级设置（平台地址与并发数）</span>
                {showAdvanced ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
              </button>

              {showAdvanced && (
                <>
                  <div className="apple-row stack-row">
                    <div className="form-grid-2">
                      <div className="form-row">
                        <label htmlFor="settingsBaseUrl">课程平台地址</label>
                        <input
                          id="settingsBaseUrl"
                          type="text"
                          value={draft.baseUrl}
                          onChange={(e) => setDraft({ ...draft, baseUrl: e.target.value })}
                          spellCheck={false}
                        />
                      </div>
                      <div className="form-row">
                        <label htmlFor="settingsTenantCode">租户代码 (tenant_code)</label>
                        <input
                          id="settingsTenantCode"
                          type="text"
                          value={draft.tenantCode}
                          onChange={(e) => setDraft({ ...draft, tenantCode: e.target.value })}
                          spellCheck={false}
                        />
                      </div>
                    </div>
                  </div>

                  <div className="apple-row stack-row">
                    <div className="form-row">
                      <label htmlFor="settingsLoginUrl">登录入口地址（留空则自动拼接）</label>
                      <input
                        id="settingsLoginUrl"
                        type="text"
                        value={draft.loginUrl ?? ''}
                        onChange={(e) => setDraft({ ...draft, loginUrl: e.target.value || null })}
                        spellCheck={false}
                      />
                    </div>
                  </div>

                  <div className="apple-row kv-row">
                    <div className="row-label-col">
                      <label htmlFor="settingsConcurrency">
                        并发请求数 · <strong>{draft.concurrency}</strong>
                      </label>
                      <span>建议保持 4–6，兼顾扫描速度与平台稳定性</span>
                    </div>
                    <input
                      id="settingsConcurrency"
                      className="apple-slider"
                      type="range"
                      min={1}
                      max={10}
                      value={draft.concurrency}
                      onChange={(e) => setDraft({ ...draft, concurrency: Number(e.target.value) })}
                    />
                  </div>
                </>
              )}
            </section>
          </div>
        </div>
      </div>
    </div>
  );
}
