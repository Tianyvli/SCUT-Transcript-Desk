import { AlertCircle, FileAudio, FolderOpen, Sparkles, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { api } from '../api';
import type { AsrConfig, AsrEnvironmentStatus } from '../types';

interface LocalImportModalProps {
  open: boolean;
  today: string;
  existingCourses: string[];
  asrConfig: AsrConfig;
  asrEnv: AsrEnvironmentStatus | null;
  taskRunning: boolean;
  onClose: () => void;
  onOpenSettings: () => void;
  onConfirm: (params: {
    filePath: string;
    courseTitle: string;
    courseDate: string;
    subTitle: string;
  }) => void;
}

export function LocalImportModal({
  open,
  today,
  existingCourses,
  asrConfig,
  asrEnv,
  taskRunning,
  onClose,
  onOpenSettings,
  onConfirm
}: LocalImportModalProps) {
  const [filePath, setFilePath] = useState('');
  const [courseTitle, setCourseTitle] = useState('');
  const [courseDate, setCourseDate] = useState(today);
  const [subTitle, setSubTitle] = useState('');

  useEffect(() => {
    if (!open) return;
    setCourseDate((prev) => prev || today);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !taskRunning) onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, today, taskRunning, onClose]);

  if (!open) return null;

  const engineReady = asrEnv
    ? asrConfig.engine === 'cloud'
      ? asrEnv.ffmpegReady && asrEnv.cloudReady
      : asrEnv.ffmpegReady && asrEnv.whisperReady && asrEnv.modelReady
    : false;

  const engineSummary =
    asrConfig.engine === 'cloud'
      ? `云端 API · ${asrConfig.cloudModel || '未配置模型'}`
      : `本机 whisper.cpp (${asrEnv?.whisperVulkan && asrConfig.useGpu ? 'Vulkan GPU' : 'CPU'}) · ${asrConfig.localModelId}`;

  const handleBrowseMedia = async () => {
    const picked = await api.pickFile(
      '选择本地课堂录音或录像文件',
      '音视频文件',
      ['mp4', 'mkv', 'mov', 'avi', 'webm', 'm4a', 'mp3', 'wav', 'flac', 'aac', 'ogg']
    );
    if (!picked) return;
    setFilePath(picked);
    const baseName = picked.split(/[\\/]/).pop() ?? '';
    const stem = baseName.replace(/\.[^.]+$/, '');
    if (!subTitle) setSubTitle(stem);
    const dateMatch = stem.match(/(20\d{2}-\d{2}-\d{2})/);
    if (dateMatch) setCourseDate(dateMatch[1]);
  };

  const canSubmit = Boolean(filePath.trim()) && engineReady && !taskRunning;

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onClick={() => {
        if (!taskRunning) onClose();
      }}
    >
      <div
        className="apple-sheet apple-sheet-wide"
        role="dialog"
        aria-modal="true"
        aria-labelledby="localImportTitle"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="sheet-header">
          <div className="sheet-title-group">
            <span className="sheet-icon-badge ai" aria-hidden="true">
              <FileAudio size={18} />
            </span>
            <div>
              <h2 id="localImportTitle">导入本地音视频进行 AI 转写</h2>
              <p className="sheet-subtitle">
                支持 MP4 / MKV / MOV / M4A / MP3 / WAV 等格式，自动归入对应课程文件夹
              </p>
            </div>
          </div>
          <button
            type="button"
            className="icon-btn-subtle"
            disabled={taskRunning}
            onClick={onClose}
            aria-label="关闭"
          >
            <X size={15} />
          </button>
        </div>

        <div className={`engine-status-strip ${engineReady ? 'ready' : 'warn'}`}>
          {engineReady ? <Sparkles size={14} /> : <AlertCircle size={14} />}
          <span>
            {engineReady
              ? `当前识别引擎：${engineSummary}`
              : '语音识别组件尚未就绪，请先前往「设置 → 语音识别」下载引擎/模型或填写 API Key'}
          </span>
          {!engineReady && (
            <button
              type="button"
              className="link-btn"
              onClick={() => {
                onClose();
                onOpenSettings();
              }}
            >
              去配置
            </button>
          )}
        </div>

        <div className="apple-group sheet-options">
          <div className="apple-row stack-row">
            <label htmlFor="localMediaPath">音视频文件</label>
            <div className="input-with-actions">
              <input
                id="localMediaPath"
                type="text"
                placeholder="请选择本地课堂录音或回放视频..."
                value={filePath}
                onChange={(e) => setFilePath(e.target.value)}
                spellCheck={false}
              />
              <button type="button" className="btn secondary" onClick={handleBrowseMedia}>
                <FolderOpen size={14} />
                <span>选取...</span>
              </button>
            </div>
          </div>

          <div className="apple-row stack-row">
            <div className="form-grid-2">
              <div className="form-row">
                <label htmlFor="localCourseTitle">归属课程名称</label>
                <input
                  id="localCourseTitle"
                  type="text"
                  list="existingCoursesDatalist"
                  placeholder="例如：机器人技术基础（可自填）"
                  value={courseTitle}
                  onChange={(e) => setCourseTitle(e.target.value)}
                />
                <datalist id="existingCoursesDatalist">
                  {existingCourses.map((c) => (
                    <option key={c} value={c} />
                  ))}
                </datalist>
              </div>

              <div className="form-row">
                <label htmlFor="localCourseDate">课次日期</label>
                <input
                  id="localCourseDate"
                  type="date"
                  value={courseDate}
                  onChange={(e) => setCourseDate(e.target.value)}
                />
              </div>
            </div>
          </div>

          <div className="apple-row stack-row">
            <div className="form-row">
              <label htmlFor="localSubTitle">课次名称（可选）</label>
              <input
                id="localSubTitle"
                type="text"
                placeholder="留空则默认使用文件名"
                value={subTitle}
                onChange={(e) => setSubTitle(e.target.value)}
              />
            </div>
          </div>
        </div>

        <div className="sheet-footer">
          <button
            type="button"
            className="btn secondary"
            disabled={taskRunning}
            onClick={onClose}
          >
            取消
          </button>
          <button
            type="button"
            className="btn primary"
            disabled={!canSubmit}
            onClick={() => {
              onConfirm({
                filePath: filePath.trim(),
                courseTitle: courseTitle.trim() || '本地导入',
                courseDate: courseDate || today,
                subTitle: subTitle.trim()
              });
              setFilePath('');
              setSubTitle('');
              onClose();
            }}
          >
            <Sparkles size={14.5} />
            <span>开始 AI 转写</span>
          </button>
        </div>
      </div>
    </div>
  );
}
