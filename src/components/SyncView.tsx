import {
  Calendar,
  FolderOpen,
  ListFilter,
  Play,
  Square,
  Trash2
} from 'lucide-react';
import { useEffect, useRef } from 'react';
import type {
  AppConfig,
  AuthStatus,
  StorageInfo,
  SyncLogPayload,
  SyncProgressPayload
} from '../types';
import { formatClock, guessSemesterStart, shiftDays } from '../utils/format';

interface SyncViewProps {
  config: AppConfig;
  storage: StorageInfo;
  today: string;
  authStatus: AuthStatus;
  startDate: string;
  endDate: string;
  onStartDateChange: (val: string) => void;
  onEndDateChange: (val: string) => void;
  onPersistDates: (start: string, end: string) => void;
  progress: SyncProgressPayload;
  logs: SyncLogPayload[];
  onClearLogs: () => void;
  onStartSync: () => void;
  onScanOnly: () => void;
  onCancel: () => void;
  onOpenOutputDir: () => void;
  onPickOutputDir: () => void;
  onDismissFirstRun: () => void;
}

export function SyncView({
  storage,
  today,
  authStatus,
  startDate,
  endDate,
  onStartDateChange,
  onEndDateChange,
  onPersistDates,
  progress,
  logs,
  onClearLogs,
  onStartSync,
  onScanOnly,
  onCancel,
  onOpenOutputDir,
  onPickOutputDir,
  onDismissFirstRun
}: SyncViewProps) {
  const logEndRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' });
  }, [logs.length]);

  const percent =
    progress.total > 0
      ? Math.min(100, Math.round((progress.current / progress.total) * 100))
      : progress.phase === 'done'
        ? 100
        : 0;

  const activePreset =
    endDate === today
      ? startDate === shiftDays(today, -7)
        ? '7d'
        : startDate === shiftDays(today, -30)
          ? '30d'
          : startDate === guessSemesterStart(today)
            ? 'semester'
            : null
      : null;

  const applyPreset = (daysOrSemester: number | 'semester') => {
    const nextStart =
      daysOrSemester === 'semester'
        ? guessSemesterStart(today)
        : shiftDays(today, -daysOrSemester);
    onStartDateChange(nextStart);
    onEndDateChange(today);
    onPersistDates(nextStart, today);
  };

  const phaseLabel: Record<SyncProgressPayload['phase'], string> = {
    idle: '准备就绪',
    auth: '等待身份认证',
    scanning: '正在扫描课表',
    exporting: '正在拉取转写',
    done: '同步完成',
    cancelled: '已取消',
    error: '运行中断'
  };

  return (
    <div className="view-shell">
      <header className="view-header">
        <div>
          <h1>同步总览</h1>
          <p className="view-subtitle">
            增量拉取百步梯学堂已结束课次的语音转写，按课程自动归档为本地文本。
          </p>
        </div>
        <div className="header-actions">
          <button
            type="button"
            className="btn secondary"
            disabled={progress.running}
            onClick={onScanOnly}
          >
            <ListFilter size={15} />
            <span>仅拉取课表</span>
          </button>
          {progress.running ? (
            <button type="button" className="btn danger" onClick={onCancel}>
              <Square size={13} />
              <span>取消同步</span>
            </button>
          ) : (
            <button type="button" className="btn primary" onClick={onStartSync}>
              <Play size={14} fill="currentColor" />
              <span>一键增量同步</span>
            </button>
          )}
        </div>
      </header>

      <div className="view-body">
        <div className="page-container">
          {storage.isFirstRun && (
            <div className="welcome-banner">
              <div className="welcome-text">
                <strong>欢迎使用 SCUT 课次转写台</strong>
                <span>
                  当前为独立模式，配置与登录态保存在系统应用目录，转写文本默认导出至：
                  <code>{storage.resolvedOutputDir}</code>
                </span>
              </div>
              <div className="welcome-actions">
                <button type="button" className="btn-xs secondary" onClick={onPickOutputDir}>
                  更改目录
                </button>
                <button type="button" className="btn-xs primary" onClick={onDismissFirstRun}>
                  确认
                </button>
              </div>
            </div>
          )}

          <div className="group-section">
            <div className="group-caption">同步范围与存储位置</div>
            <section className="apple-group">
              <div className="apple-row range-row">
                <div className="range-inputs">
                  <label className="inline-field">
                    <span>
                      <Calendar size={13.5} /> 起始
                    </span>
                    <input
                      type="date"
                      value={startDate}
                      max={endDate || today}
                      disabled={progress.running}
                      onChange={(e) => onStartDateChange(e.target.value)}
                      onBlur={() => onPersistDates(startDate, endDate)}
                    />
                  </label>
                  <span className="range-sep">至</span>
                  <label className="inline-field">
                    <span>结束</span>
                    <input
                      type="date"
                      value={endDate}
                      min={startDate}
                      max={today}
                      disabled={progress.running}
                      onChange={(e) => onEndDateChange(e.target.value)}
                      onBlur={() => onPersistDates(startDate, endDate)}
                    />
                  </label>
                </div>

                <div className="segmented" role="group" aria-label="快捷时间范围">
                  <button
                    type="button"
                    className={activePreset === '7d' ? 'active' : ''}
                    disabled={progress.running}
                    onClick={() => applyPreset(7)}
                  >
                    近 7 天
                  </button>
                  <button
                    type="button"
                    className={activePreset === '30d' ? 'active' : ''}
                    disabled={progress.running}
                    onClick={() => applyPreset(30)}
                  >
                    近 30 天
                  </button>
                  <button
                    type="button"
                    className={activePreset === 'semester' ? 'active' : ''}
                    disabled={progress.running}
                    onClick={() => applyPreset('semester')}
                  >
                    本学期
                  </button>
                </div>
              </div>

              <div className="apple-row output-row">
                <div className="output-path-group">
                  <span className="output-label">输出目录</span>
                  <code className="output-path" title={storage.resolvedOutputDir}>
                    {storage.resolvedOutputDir}
                  </code>
                </div>
                <div className="output-actions">
                  <button
                    type="button"
                    className="link-btn"
                    onClick={onPickOutputDir}
                    disabled={progress.running}
                  >
                    更改目录
                  </button>
                  <button type="button" className="link-btn" onClick={onOpenOutputDir}>
                    <FolderOpen size={13.5} />
                    <span>打开文件夹</span>
                  </button>
                </div>
              </div>
            </section>
          </div>

          <div className="group-section">
            <div className="group-caption">任务状态</div>
            <section className="apple-group progress-card" data-phase={progress.phase}>
              <div className="progress-head">
                <div className="progress-status">
                  <span className="phase-pill" data-phase={progress.phase}>
                    {phaseLabel[progress.phase]}
                  </span>
                  <span className="progress-msg">
                    {progress.message ||
                      (authStatus.loggedIn
                        ? '登录态有效，点击“一键增量同步”将自动跳过未变更课次。'
                        : '点击“一键增量同步”时如未登录，将自动弹出官方登录窗并在认证后继续。')}
                  </span>
                </div>
                {progress.total > 0 && (
                  <span className="progress-num">
                    {progress.current} / {progress.total} · {percent}%
                  </span>
                )}
              </div>

              <div className="progress-track-wrap">
                <div className="progress-track">
                  <div
                    className={`progress-fill ${progress.running && progress.total === 0 ? 'indeterminate' : ''}`}
                    style={{ width: progress.running && progress.total === 0 ? '35%' : `${percent}%` }}
                  />
                </div>
              </div>

              <div className="metrics-strip">
                <div className="metric">
                  <span className="metric-label">扫描课次</span>
                  <strong className="metric-val">{progress.stats.courseCount}</strong>
                </div>
                <div className="metric">
                  <span className="metric-label">新增 / 更新</span>
                  <strong className="metric-val accent">{progress.stats.writtenCount}</strong>
                </div>
                <div className="metric">
                  <span className="metric-label">未变化跳过</span>
                  <strong className="metric-val">{progress.stats.unchangedCount}</strong>
                </div>
                <div className="metric">
                  <span className="metric-label">暂无转写</span>
                  <strong className="metric-val muted">{progress.stats.emptyCount}</strong>
                </div>
              </div>
            </section>
          </div>

          <div className="group-section log-section">
            <div className="group-caption-row">
              <span className="group-caption">活动记录</span>
              {logs.length > 0 && (
                <button type="button" className="link-btn muted" onClick={onClearLogs}>
                  <Trash2 size={12.5} />
                  <span>清空</span>
                </button>
              )}
            </div>
            <section className="apple-group log-card">
              <div className="log-console" role="log" aria-live="polite">
                {logs.length === 0 ? (
                  <div className="log-empty">
                    运行同步或拉取课表后，实时进度与保存记录将按时间顺序显示在这里。
                  </div>
                ) : (
                  logs.map((item, idx) => (
                    <div key={`${item.time}-${idx}`} className={`log-line level-${item.level}`}>
                      <span className="log-dot" aria-hidden="true" />
                      <span className="log-time">{formatClock(item.time)}</span>
                      <span className="log-text">{item.message}</span>
                    </div>
                  ))
                )}
                <div ref={logEndRef} />
              </div>
            </section>
          </div>
        </div>
      </div>
    </div>
  );
}
