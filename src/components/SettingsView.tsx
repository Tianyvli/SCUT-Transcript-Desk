import {
  ChevronDown,
  ChevronRight,
  FolderOpen,
  HardDrive,
  Save
} from 'lucide-react';
import { useEffect, useState } from 'react';
import type { AppConfig, StorageInfo } from '../types';

interface SettingsViewProps {
  config: AppConfig;
  storage: StorageInfo;
  taskRunning: boolean;
  onSaveConfig: (next: AppConfig) => Promise<void>;
  onPickOutputDir: () => Promise<string | null>;
  onOpenOutputDir: () => void;
  onOpenDataFolder: () => void;
}

export function SettingsView({
  config,
  storage,
  taskRunning,
  onSaveConfig,
  onPickOutputDir,
  onOpenOutputDir,
  onOpenDataFolder
}: SettingsViewProps) {
  const [draft, setDraft] = useState<AppConfig>(config);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setDraft(config);
  }, [config]);

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveConfig(draft);
    } finally {
      setSaving(false);
    }
  };

  const handleBrowse = async () => {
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

  return (
    <div className="view-shell">
      <header className="view-header">
        <div>
          <h1>设置</h1>
          <p className="view-subtitle">外观偏好、转写输出目录、便携存储与平台请求参数。</p>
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
                  <button type="button" className="btn secondary" onClick={handleBrowse}>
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
                        ? '已自动识别程序同级目录的 config.json，配置、登录态缓存与清单均保存在当前文件夹。发给同学只需发送单独的 .exe，不会携带你的个人数据。'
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
