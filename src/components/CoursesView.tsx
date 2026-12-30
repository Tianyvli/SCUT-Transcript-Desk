import {
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  Download,
  FileAudio,
  FileStack,
  FileWarning,
  Film,
  Layers,
  MicOff,
  Presentation,
  RefreshCw,
  RotateCw,
  Search,
  Sparkles,
  X
} from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import type {
  AsrProgressPayload,
  CourseSession,
  PptProgressPayload,
  SyncProgressPayload
} from '../types';
import { formatDateTime } from '../utils/format';

interface CoursesViewProps {
  courses: CourseSession[];
  startDate: string;
  endDate: string;
  taskRunning: boolean;
  progress: SyncProgressPayload;
  asrProgress: AsrProgressPayload;
  pptProgress: PptProgressPayload;
  onScanCourses: () => void;
  onCancel: () => void;
  onDismissAsrFailures: () => void;
  onDismissPptFailures: () => void;
  onExportSelected: (sessions: CourseSession[], forceOverwrite: boolean) => void;
  onTranscribeSessions: (sessions: CourseSession[]) => void;
  onExportPptSessions: (sessions: CourseSession[], mode: 'platform' | 'video_fallback') => void;
  onOpenPdf: (relativePath: string) => void;
  onRevealFile: (relativePath: string) => void;
  onMergeCoursePptPdfs: (courseTitle: string, sessions: CourseSession[]) => void;
  onOpenLocalImport: () => void;
  onExportCourseMerged: (courseTitle: string, relativePaths: string[]) => void;
  onOpenInReader: (relativePath: string) => void;
}

interface CourseSummary {
  courseTitle: string;
  sessions: CourseSession[];
  exportedCount: number;
  aiCount: number;
  pptCount: number;
  pendingCount: number;
  emptyCount: number;
}

type StatusFilter = 'all' | 'pending' | 'empty' | 'exported';

function isPendingStatus(status: CourseSession['exportStatus']) {
  return status === 'pending' || status === 'missing_file';
}

function isExportedStatus(status: CourseSession['exportStatus']) {
  return status === 'exported' || status === 'ai_exported';
}

function isPptExported(session: CourseSession) {
  return (
    (session.pptStatus === 'exported' || session.pptStatus === 'video_exported') &&
    Boolean(session.pptFile)
  );
}

const PPT_STAGE_LABELS: Record<PptProgressPayload['stage'], string> = {
  idle: '空闲',
  auth: '校验登录',
  fetching: '查询抓拍',
  downloading: '下载幻灯片',
  extracting: '视频抽帧中',
  dedup: '智能去重',
  building: '生成 PDF',
  done: '已完成',
  cancelled: '已取消',
  error: '失败'
};

const ASR_STAGE_LABELS: Record<AsrProgressPayload['stage'], string> = {
  idle: '空闲',
  auth: '校验登录',
  replay: '解析回放',
  audio: '提取音频',
  transcribing: 'AI 识别中',
  saving: '保存讲义',
  done: '已完成',
  cancelled: '已取消',
  error: '失败'
};

export function CoursesView({
  courses,
  startDate,
  endDate,
  taskRunning,
  progress,
  asrProgress,
  pptProgress,
  onScanCourses,
  onCancel,
  onDismissAsrFailures,
  onDismissPptFailures,
  onExportSelected,
  onTranscribeSessions,
  onExportPptSessions,
  onOpenPdf,
  onRevealFile,
  onMergeCoursePptPdfs,
  onOpenLocalImport,
  onExportCourseMerged,
  onOpenInReader
}: CoursesViewProps) {
  const [selectedCourse, setSelectedCourse] = useState<string>('__ALL__');
  const [courseSearch, setCourseSearch] = useState('');
  const [lessonQuery, setLessonQuery] = useState('');
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all');
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());

  const allCourseSummaries = useMemo<CourseSummary[]>(() => {
    const map = new Map<string, CourseSession[]>();
    for (const item of courses) {
      const list = map.get(item.courseTitle) ?? [];
      list.push(item);
      map.set(item.courseTitle, list);
    }
    return [...map.entries()]
      .map(([courseTitle, sessions]) => ({
        courseTitle,
        sessions,
        exportedCount: sessions.filter((s) => isExportedStatus(s.exportStatus)).length,
        aiCount: sessions.filter((s) => s.exportStatus === 'ai_exported').length,
        pptCount: sessions.filter((s) => isPptExported(s)).length,
        pendingCount: sessions.filter((s) => isPendingStatus(s.exportStatus)).length,
        emptyCount: sessions.filter((s) => s.exportStatus === 'empty_last_time').length
      }))
      .sort((a, b) => a.courseTitle.localeCompare(b.courseTitle, 'zh-CN'));
  }, [courses]);

  // Reset selectedCourse if it no longer exists after a re-scan
  useEffect(() => {
    if (
      selectedCourse !== '__ALL__' &&
      !allCourseSummaries.some((c) => c.courseTitle === selectedCourse)
    ) {
      setSelectedCourse('__ALL__');
    }
  }, [allCourseSummaries, selectedCourse]);

  const visibleDirectory = useMemo(() => {
    const q = courseSearch.trim().toLowerCase();
    if (!q) return allCourseSummaries;
    return allCourseSummaries.filter((c) => c.courseTitle.toLowerCase().includes(q));
  }, [allCourseSummaries, courseSearch]);

  // Lessons inside currently selected course (or all courses)
  const scopedSessions = useMemo(() => {
    if (selectedCourse === '__ALL__') return courses;
    return courses.filter((c) => c.courseTitle === selectedCourse);
  }, [courses, selectedCourse]);

  const scopeCounts = useMemo(() => {
    let exported = 0;
    let aiExported = 0;
    let pptExported = 0;
    let pending = 0;
    let empty = 0;
    for (const s of scopedSessions) {
      if (isPptExported(s)) pptExported += 1;
      if (s.exportStatus === 'exported') {
        exported += 1;
      } else if (s.exportStatus === 'ai_exported') {
        exported += 1;
        aiExported += 1;
      } else if (s.exportStatus === 'empty_last_time') {
        empty += 1;
      } else {
        pending += 1;
      }
    }
    return { total: scopedSessions.length, exported, aiExported, pptExported, pending, empty };
  }, [scopedSessions]);

  const filteredSessions = useMemo(() => {
    const q = lessonQuery.trim().toLowerCase();
    return scopedSessions.filter((session) => {
      if (statusFilter === 'exported' && !isExportedStatus(session.exportStatus)) return false;
      if (statusFilter === 'empty' && session.exportStatus !== 'empty_last_time') return false;
      if (statusFilter === 'pending' && !isPendingStatus(session.exportStatus)) return false;
      if (!q) return true;
      return (
        session.courseTitle.toLowerCase().includes(q) ||
        session.subTitle.toLowerCase().includes(q) ||
        session.courseDate.includes(q) ||
        session.subId.includes(q)
      );
    });
  }, [scopedSessions, statusFilter, lessonQuery]);

  const groupedFiltered = useMemo<CourseSummary[]>(() => {
    const map = new Map<string, CourseSession[]>();
    for (const item of filteredSessions) {
      const list = map.get(item.courseTitle) ?? [];
      list.push(item);
      map.set(item.courseTitle, list);
    }
    return [...map.entries()]
      .map(([courseTitle, sessions]) => ({
        courseTitle,
        sessions,
        exportedCount: sessions.filter((s) => isExportedStatus(s.exportStatus)).length,
        aiCount: sessions.filter((s) => s.exportStatus === 'ai_exported').length,
        pptCount: sessions.filter((s) => isPptExported(s)).length,
        pendingCount: sessions.filter((s) => isPendingStatus(s.exportStatus)).length,
        emptyCount: sessions.filter((s) => s.exportStatus === 'empty_last_time').length
      }))
      .sort((a, b) => a.courseTitle.localeCompare(b.courseTitle, 'zh-CN'));
  }, [filteredSessions]);

  const selectedSessions = useMemo(
    () => courses.filter((c) => selectedIds.has(c.subId)),
    [courses, selectedIds]
  );

  const toggleOne = (subId: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(subId)) next.delete(subId);
      else next.add(subId);
      return next;
    });
  };

  const toggleBatch = (sessions: CourseSession[]) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      const allSelected = sessions.length > 0 && sessions.every((s) => next.has(s.subId));
      for (const s of sessions) {
        if (allSelected) next.delete(s.subId);
        else next.add(s.subId);
      }
      return next;
    });
  };

  const selectByPredicate = (predicate: (s: CourseSession) => boolean) => {
    const targets = scopedSessions.filter(predicate).map((s) => s.subId);
    setSelectedIds(new Set(targets));
  };

  const toggleCollapse = (title: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(title)) next.delete(title);
      else next.add(title);
      return next;
    });
  };

  const renderProgressBanner = () => {
    if (asrProgress.running) {
      const workers = asrProgress.activeWorkers ?? [];
      const isParallel = workers.length > 1;
      const done = asrProgress.completedCount ?? 0;

      return (
        <div className="asr-progress-banner">
          <div className="asr-banner-top">
            <div className="asr-banner-left">
              <span className="asr-stage-pill">
                <Sparkles size={11.5} />
                {isParallel
                  ? `并行识别 (${workers.length} 路)`
                  : ASR_STAGE_LABELS[asrProgress.stage] || 'AI 处理中'}
              </span>
              {asrProgress.itemTotal > 0 && (
                <span className="asr-item-counter">
                  {isParallel
                    ? `已完成 ${done}/${asrProgress.itemTotal}`
                    : `${asrProgress.itemIndex}/${asrProgress.itemTotal}`}
                </span>
              )}
              <span className="asr-banner-title" title={asrProgress.currentTitle || asrProgress.message}>
                {asrProgress.currentTitle ? `${asrProgress.currentTitle} · ` : ''}
                {asrProgress.message}
              </span>
            </div>
            <div className="asr-banner-right">
              <span className="asr-percent">{asrProgress.percent}%</span>
              <button type="button" className="btn-xs ghost" onClick={onCancel}>
                取消
              </button>
            </div>
          </div>
          <div className="progress-track">
            <div
              className="progress-fill ai-fill"
              style={{ width: `${Math.max(4, asrProgress.percent)}%` }}
            />
          </div>
          {workers.length > 0 && (
            <div className="asr-workers-grid">
              {workers.map((w) => (
                <div key={w.itemIndex} className="asr-worker-row">
                  <span className="asr-worker-idx">#{w.itemIndex}</span>
                  <span className="asr-worker-title" title={w.title}>
                    {w.title}
                  </span>
                  <span className="asr-worker-msg">{w.message}</span>
                  <div className="asr-worker-track">
                    <div
                      className="asr-worker-fill"
                      style={{ width: `${Math.max(4, w.percent)}%` }}
                    />
                  </div>
                  <span className="asr-worker-pct">{w.percent}%</span>
                </div>
              ))}
            </div>
          )}
          {asrProgress.prefetchMessage && (
            <div className="asr-prefetch-line">
              <span className="asr-prefetch-pill">单路预提取</span>
              <span className="asr-prefetch-text" title={asrProgress.prefetchTitle || ''}>
                {asrProgress.prefetchTitle ? `${asrProgress.prefetchTitle} · ` : ''}
                {asrProgress.prefetchMessage}
              </span>
            </div>
          )}
        </div>
      );
    }

    if (pptProgress.running) {
      return (
        <div className="asr-progress-banner ppt-banner">
          <div className="asr-banner-top">
            <div className="asr-banner-left">
              <span className="asr-stage-pill ppt-pill">
                <Presentation size={11.5} />
                {PPT_STAGE_LABELS[pptProgress.stage] || 'PPT 导出中'}
              </span>
              {pptProgress.itemTotal > 0 && (
                <span className="asr-item-counter">
                  {pptProgress.itemIndex}/{pptProgress.itemTotal}
                </span>
              )}
              <span
                className="asr-banner-title"
                title={pptProgress.currentTitle || pptProgress.message}
              >
                {pptProgress.currentTitle ? `${pptProgress.currentTitle} · ` : ''}
                {pptProgress.message}
              </span>
            </div>
            <div className="asr-banner-right">
              <span className="asr-percent ppt-pct">{pptProgress.percent}%</span>
              <button type="button" className="btn-xs ghost" onClick={onCancel}>
                取消
              </button>
            </div>
          </div>
          <div className="progress-track">
            <div
              className="progress-fill ppt-fill"
              style={{ width: `${Math.max(4, pptProgress.percent)}%` }}
            />
          </div>
        </div>
      );
    }

    if (!asrProgress.running && asrProgress.failures && asrProgress.failures.length > 0) {
      return (
        <div className="asr-failure-card">
          <div className="asr-failure-head">
            <span className="asr-failure-title">
              <AlertTriangle size={14} />
              <span>
                最近一次 AI 转写有 {asrProgress.failures.length} 节课次跳过或失败
              </span>
            </span>
            <button
              type="button"
              className="icon-btn-subtle"
              title="关闭提示"
              onClick={onDismissAsrFailures}
            >
              <X size={13} />
            </button>
          </div>
          <ul className="asr-failure-list">
            {asrProgress.failures.map((item, idx) => (
              <li key={idx}>{item}</li>
            ))}
          </ul>
        </div>
      );
    }

    if (!pptProgress.running && pptProgress.failures && pptProgress.failures.length > 0) {
      return (
        <div className="asr-failure-card">
          <div className="asr-failure-head">
            <span className="asr-failure-title">
              <AlertTriangle size={14} />
              <span>
                最近一次 PPT 导出有 {pptProgress.failures.length} 节课次跳过或失败
              </span>
            </span>
            <button
              type="button"
              className="icon-btn-subtle"
              title="关闭提示"
              onClick={onDismissPptFailures}
            >
              <X size={13} />
            </button>
          </div>
          <ul className="asr-failure-list">
            {pptProgress.failures.map((item, idx) => (
              <li key={idx}>{item}</li>
            ))}
          </ul>
        </div>
      );
    }

    if (progress.running) {
      return (
        <div className="selection-bar">
          <span>{progress.message || '正在处理课次任务...'}</span>
          <button type="button" className="btn-xs ghost" onClick={onCancel}>
            取消
          </button>
        </div>
      );
    }

    return null;
  };

  const renderLessonRow = (session: CourseSession) => {
    const checked = selectedIds.has(session.subId);
    const isEmpty = session.exportStatus === 'empty_last_time';
    const isAiExported = session.exportStatus === 'ai_exported';
    const isOfficialExported = session.exportStatus === 'exported';
    const hasFile = isExportedStatus(session.exportStatus) && Boolean(session.exportedFile);
    const hasPpt = isPptExported(session);
    const pptEmpty = session.pptStatus === 'empty_last_time';
    const pptIsVideo = session.pptStatus === 'video_exported';

    return (
      <div key={session.subId} className={`lesson-row ${checked ? 'checked' : ''}`}>
        <input
          type="checkbox"
          checked={checked}
          onChange={() => toggleOne(session.subId)}
          aria-label={`选择 ${session.courseDate} ${session.courseTitle}`}
        />
        <span className="lesson-date">{session.courseDate}</span>
        <span className="lesson-title" title={session.subTitle || `课次 #${session.subId}`}>
          {session.subTitle || `课次 #${session.subId}`}
        </span>
        <span className={`status-tag ${session.exportStatus}`}>
          {isOfficialExported && (
            <>
              <CheckCircle2 size={12} /> 已导出
            </>
          )}
          {isAiExported && (
            <>
              <Sparkles size={12} /> AI 已转写
            </>
          )}
          {isEmpty && (
            <>
              <MicOff size={12} /> 暂无转写
            </>
          )}
          {session.exportStatus === 'pending' && (
            <>
              <Clock size={12} /> 待导出
            </>
          )}
          {session.exportStatus === 'missing_file' && (
            <>
              <FileWarning size={12} /> 文件缺失
            </>
          )}
        </span>
        <span
          className="lesson-time"
          title={isEmpty ? '上次检测时间' : isAiExported ? 'AI 转写保存时间' : '最近导出时间'}
        >
          {session.exportedAt
            ? `${formatDateTime(session.exportedAt)}${isEmpty ? ' 检测' : ''}`
            : ''}
        </span>
        <div className="lesson-actions">
          {hasFile && (
            <button
              type="button"
              className="link-btn"
              onClick={() => onOpenInReader(session.exportedFile!)}
            >
              阅读
            </button>
          )}
          {hasPpt ? (
            <button
              type="button"
              className="link-btn ppt-done"
              title={`点击用系统默认 PDF 阅读器打开（${pptIsVideo ? '视频抽帧' : '平台抓拍'}${session.pptPageCount ? ` · ${session.pptPageCount} 页` : ''}；右键在文件夹中定位）`}
              onClick={() => onOpenPdf(session.pptFile!)}
              onContextMenu={(e) => {
                e.preventDefault();
                onRevealFile(session.pptFile!);
              }}
            >
              <Presentation size={12} />
              <span>{session.pptPageCount ? `PPT ${session.pptPageCount}p` : '打开 PPT'}</span>
            </button>
          ) : pptEmpty ? (
            <button
              type="button"
              className="link-btn ppt-fallback"
              disabled={taskRunning}
              title="百步梯平台暂无 PPT 翻页抓拍；点击从回放视频按画面变化抽帧生成 PDF"
              onClick={() => onExportPptSessions([session], 'video_fallback')}
            >
              <Film size={12} />
              <span>抽帧 PPT</span>
            </button>
          ) : (
            <button
              type="button"
              className="link-btn ppt"
              disabled={taskRunning}
              title="拉取百步梯平台 PPT 翻页抓拍并保存为 PDF"
              onClick={() => onExportPptSessions([session], 'platform')}
            >
              <Presentation size={12} />
              <span>存 PPT</span>
            </button>
          )}
          <button
            type="button"
            className="link-btn ai"
            disabled={taskRunning}
            title={
              isAiExported
                ? '使用当前 AI 语音引擎重新转写本节课'
                : isOfficialExported
                  ? '使用当前 AI 语音引擎转写并替换官方文本（随时可点「重拉官方」恢复）'
                  : '自动提取回放音频并进行 AI 语音识别'
            }
            onClick={() => onTranscribeSessions([session])}
          >
            <Sparkles size={12} />
            <span>{isAiExported ? '重转 AI' : 'AI 转写'}</span>
          </button>
          <button
            type="button"
            className="link-btn muted"
            disabled={taskRunning}
            title={
              isAiExported
                ? '重新拉取百步梯官方转写并恢复为官方版本'
                : undefined
            }
            onClick={() => onExportSelected([session], isOfficialExported || isAiExported)}
          >
            {isOfficialExported ? '重拉' : isAiExported ? '重拉官方' : isEmpty ? '重试' : '导出'}
          </button>
        </div>
      </div>
    );
  };

  if (courses.length === 0) {
    return (
      <div className="view-shell">
        <header className="view-header">
          <div>
            <h1>课程库</h1>
            <p className="view-subtitle">
              时间范围 {startDate} 至 {endDate}，按课程二级目录浏览并管理官方与 AI 转写。
            </p>
          </div>
          <div className="header-actions">
            <button
              type="button"
              className="btn secondary"
              disabled={taskRunning}
              onClick={onOpenLocalImport}
            >
              <FileAudio size={15} />
              <span>导入本地音视频</span>
            </button>
            <button
              type="button"
              className="btn primary"
              disabled={taskRunning}
              onClick={onScanCourses}
            >
              <RefreshCw size={15} className={taskRunning ? 'spin' : ''} />
              <span>拉取课表</span>
            </button>
          </div>
        </header>
        <div className="view-body">
          {renderProgressBanner()}
          <div className="empty-state">
            <BookOpen size={32} strokeWidth={1.6} />
            <h3>{taskRunning ? '正在处理任务...' : '尚未加载当前时间段的课表'}</h3>
            <p>
              {taskRunning
                ? asrProgress.running
                  ? asrProgress.message
                  : progress.message || '正在校验会话并并发扫描所选日期范围内的已结束课次。'
                : `点击下方按钮即可并发扫描 ${startDate} 至 ${endDate} 的账号课表；也可直接导入本地课堂录音/视频进行 AI 转写。`}
            </p>
            {!taskRunning && (
              <button
                type="button"
                className="btn primary"
                disabled={taskRunning}
                onClick={onScanCourses}
              >
                <RefreshCw size={15} />
                <span>立即拉取课表</span>
              </button>
            )}
          </div>
        </div>
      </div>
    );
  }

  const allTotalExported = courses.filter((c) => isExportedStatus(c.exportStatus)).length;
  const isSingleCourse = selectedCourse !== '__ALL__';
  const singleAllChecked =
    isSingleCourse &&
    filteredSessions.length > 0 &&
    filteredSessions.every((s) => selectedIds.has(s.subId));
  const singleSomeChecked =
    isSingleCourse &&
    !singleAllChecked &&
    filteredSessions.some((s) => selectedIds.has(s.subId));

  return (
    <div className="courses-layout">
      <aside className="courses-nav" aria-label="课程二级目录">
        <div className="courses-nav-head">
          <h2>课程目录 ({allCourseSummaries.length})</h2>
          <button
            type="button"
            className="icon-btn-subtle"
            title="刷新课表"
            disabled={taskRunning}
            onClick={onScanCourses}
          >
            <RefreshCw size={14} className={taskRunning ? 'spin' : ''} />
          </button>
        </div>

        <div className="reader-tree-search">
          <Search size={13} />
          <input
            type="text"
            placeholder="筛选课程..."
            value={courseSearch}
            onChange={(e) => setCourseSearch(e.target.value)}
          />
          {courseSearch && (
            <button type="button" className="icon-btn-subtle" onClick={() => setCourseSearch('')}>
              <X size={12} />
            </button>
          )}
        </div>

        <div className="courses-nav-list">
          <button
            type="button"
            className={`course-dir-item all-item ${selectedCourse === '__ALL__' ? 'active' : ''}`}
            onClick={() => setSelectedCourse('__ALL__')}
          >
            <div className="course-dir-top">
              <Layers size={14} />
              <span className="course-dir-name">全部课程</span>
              <span className="course-dir-ratio">
                {allTotalExported}/{courses.length}
              </span>
            </div>
            <span className="course-dir-sub">
              {startDate} 至 {endDate}
            </span>
          </button>

          <div className="courses-nav-divider" />

          {visibleDirectory.length === 0 ? (
            <div className="empty-inline">未找到匹配课程</div>
          ) : (
            visibleDirectory.map((course) => {
              const active = selectedCourse === course.courseTitle;
              const allDone = course.exportedCount === course.sessions.length;
              const subParts: string[] = [];
              if (course.pendingCount > 0) subParts.push(`${course.pendingCount} 待导`);
              if (course.emptyCount > 0) subParts.push(`${course.emptyCount} 暂无转写`);
              if (course.aiCount > 0) subParts.push(`${course.aiCount} AI`);
              if (course.pptCount > 0) subParts.push(`${course.pptCount} PPT`);
              if (subParts.length === 0) subParts.push('全部已导出');

              return (
                <button
                  key={course.courseTitle}
                  type="button"
                  className={`course-dir-item ${active ? 'active' : ''}`}
                  onClick={() => setSelectedCourse(course.courseTitle)}
                >
                  <div className="course-dir-top">
                    <span className="course-dir-name" title={course.courseTitle}>
                      {course.courseTitle}
                    </span>
                    <span className={`course-dir-ratio ${allDone ? 'complete' : ''}`}>
                      {course.exportedCount}/{course.sessions.length}
                    </span>
                  </div>
                  <span className="course-dir-sub">{subParts.join(' · ')}</span>
                </button>
              );
            })
          )}
        </div>
      </aside>

      <section className="courses-main">
        <header className="view-header">
          <div>
            <h1>{isSingleCourse ? selectedCourse : '全部课程'}</h1>
            <p className="view-subtitle">
              共 {scopeCounts.total} 节 · 已导出 {scopeCounts.exported}
              {scopeCounts.aiExported > 0 ? `（含 AI ${scopeCounts.aiExported}）` : ''}
              {scopeCounts.pptExported > 0 ? ` · PPT ${scopeCounts.pptExported}` : ''} · 暂无转写{' '}
              {scopeCounts.empty} · 待导出 {scopeCounts.pending}
            </p>
          </div>
          <div className="header-actions">
            <button
              type="button"
              className="btn secondary"
              disabled={taskRunning}
              title="导入本地 MP4 / MP3 / M4A 等课堂音视频进行 AI 转写"
              onClick={onOpenLocalImport}
            >
              <FileAudio size={15} />
              <span>导入本地音视频</span>
            </button>
            {isSingleCourse && scopeCounts.pptExported > 0 && (
              <button
                type="button"
                className="btn secondary"
                disabled={taskRunning}
                title={`将已导出的 ${scopeCounts.pptExported} 节 PPT PDF 无损合并为一份带分章书签的 PDF`}
                onClick={() => onMergeCoursePptPdfs(selectedCourse, scopedSessions)}
              >
                <Presentation size={15} />
                <span>合并导出 PDF</span>
              </button>
            )}
            {isSingleCourse && scopeCounts.exported > 0 && (
              <button
                type="button"
                className="btn secondary"
                disabled={taskRunning}
                onClick={() => {
                  const paths = scopedSessions
                    .filter((s) => isExportedStatus(s.exportStatus) && s.exportedFile)
                    .map((s) => s.exportedFile as string);
                  if (paths.length > 0) {
                    onExportCourseMerged(selectedCourse, paths);
                  }
                }}
              >
                <FileStack size={15} />
                <span>合并导出 MD</span>
              </button>
            )}
            {taskRunning ? (
              <button type="button" className="btn danger" onClick={onCancel}>
                取消任务
              </button>
            ) : (
              <button type="button" className="btn secondary" onClick={onScanCourses}>
                <RefreshCw size={15} />
                <span>刷新课表</span>
              </button>
            )}
          </div>
        </header>

        {(() => {
          const banner = renderProgressBanner();
          return banner ? <div className="courses-banner-dock">{banner}</div> : null;
        })()}

        <div className="view-body">
          <div className="toolbar-row">
            <div className="search-input">
              <Search size={14} />
              <input
                type="text"
                placeholder={isSingleCourse ? '搜索日期、课次名或 ID...' : '搜索课程名、日期或课次 ID...'}
                value={lessonQuery}
                onChange={(e) => setLessonQuery(e.target.value)}
              />
              {lessonQuery && (
                <button type="button" className="icon-btn-subtle" onClick={() => setLessonQuery('')}>
                  <X size={12} />
                </button>
              )}
            </div>

            <div className="segmented" role="group" aria-label="导出状态筛选">
              <button
                type="button"
                className={statusFilter === 'all' ? 'active' : ''}
                onClick={() => setStatusFilter('all')}
              >
                全部 ({scopeCounts.total})
              </button>
              <button
                type="button"
                className={statusFilter === 'pending' ? 'active' : ''}
                onClick={() => setStatusFilter('pending')}
              >
                待导出 ({scopeCounts.pending})
              </button>
              <button
                type="button"
                className={statusFilter === 'empty' ? 'active' : ''}
                onClick={() => setStatusFilter('empty')}
              >
                暂无转写 ({scopeCounts.empty})
              </button>
              <button
                type="button"
                className={statusFilter === 'exported' ? 'active' : ''}
                onClick={() => setStatusFilter('exported')}
              >
                已导出 ({scopeCounts.exported})
              </button>
            </div>

            {scopeCounts.pending > 0 ? (
              <button
                type="button"
                className="link-btn"
                disabled={taskRunning}
                onClick={() => selectByPredicate((s) => isPendingStatus(s.exportStatus))}
              >
                全选待导出
              </button>
            ) : scopeCounts.empty > 0 ? (
              <button
                type="button"
                className="link-btn"
                disabled={taskRunning}
                onClick={() => selectByPredicate((s) => s.exportStatus === 'empty_last_time')}
              >
                勾选全部无转写
              </button>
            ) : null}
          </div>

          {selectedSessions.length > 0 && (
            <div className="selection-bar">
              <span>已勾选 {selectedSessions.length} 节课次</span>
              <div className="selection-actions">
                <button
                  type="button"
                  className="btn-xs ppt-primary"
                  disabled={taskRunning}
                  title="优先拉取百步梯平台 PPT 翻页抓拍并保存为无损 PDF（无抓拍课次自动跳过提示）"
                  onClick={() => {
                    onExportPptSessions(selectedSessions, 'platform');
                    setSelectedIds(new Set());
                  }}
                >
                  <Presentation size={13} />
                  <span>保存 PPT (PDF)</span>
                </button>
                {selectedSessions.every((s) => s.pptStatus === 'empty_last_time') && (
                  <button
                    type="button"
                    className="btn-xs secondary"
                    disabled={taskRunning}
                    title="从回放视频按画面变化抽帧去重生成 PDF（严格单路下载）"
                    onClick={() => {
                      onExportPptSessions(selectedSessions, 'video_fallback');
                      setSelectedIds(new Set());
                    }}
                  >
                    <Film size={13} />
                    <span>视频抽帧 PPT</span>
                  </button>
                )}
                <button
                  type="button"
                  className="btn-xs ai-primary"
                  disabled={taskRunning}
                  onClick={() => {
                    onTranscribeSessions(selectedSessions);
                    setSelectedIds(new Set());
                  }}
                >
                  <Sparkles size={13} />
                  <span>AI 语音转写所选</span>
                </button>
                <button
                  type="button"
                  className="btn-xs primary"
                  disabled={taskRunning}
                  onClick={() => {
                    onExportSelected(selectedSessions, false);
                    setSelectedIds(new Set());
                  }}
                >
                  <Download size={13} />
                  <span>导出 / 重试所选</span>
                </button>
                <button
                  type="button"
                  className="btn-xs secondary"
                  disabled={taskRunning}
                  onClick={() => {
                    onExportSelected(selectedSessions, true);
                    setSelectedIds(new Set());
                  }}
                >
                  <RotateCw size={13} />
                  <span>强制重拉官方</span>
                </button>
                <button
                  type="button"
                  className="btn-xs ghost"
                  onClick={() => setSelectedIds(new Set())}
                >
                  取消勾选
                </button>
              </div>
            </div>
          )}

          {filteredSessions.length === 0 ? (
            <div className="empty-inline">当前筛选条件下没有匹配的课次。</div>
          ) : isSingleCourse ? (
            <section className="course-group">
              <div className="course-group-head">
                <input
                  type="checkbox"
                  checked={singleAllChecked}
                  ref={(el) => {
                    if (el) el.indeterminate = singleSomeChecked;
                  }}
                  onChange={() => toggleBatch(filteredSessions)}
                  aria-label={`全选 ${selectedCourse}`}
                />
                <span className="course-group-title">课次列表</span>
                <span className="course-group-meta">
                  显示 {filteredSessions.length} / {scopeCounts.total} 节
                </span>
              </div>
              <div className="lesson-list">
                {filteredSessions.map((session) => renderLessonRow(session))}
              </div>
            </section>
          ) : (
            <div className="course-groups">
              {groupedFiltered.map((group) => {
                const isCollapsed = collapsed.has(group.courseTitle);
                const allSelected = group.sessions.every((s) => selectedIds.has(s.subId));
                const someSelected =
                  !allSelected && group.sessions.some((s) => selectedIds.has(s.subId));

                return (
                  <section key={group.courseTitle} className="course-group">
                    <div className="course-group-head">
                      <input
                        type="checkbox"
                        checked={allSelected}
                        ref={(el) => {
                          if (el) el.indeterminate = someSelected;
                        }}
                        onChange={() => toggleBatch(group.sessions)}
                        aria-label={`全选 ${group.courseTitle}`}
                      />
                      <button
                        type="button"
                        className="course-group-toggle"
                        onClick={() => toggleCollapse(group.courseTitle)}
                      >
                        {isCollapsed ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
                        <span className="course-group-title">{group.courseTitle}</span>
                        <span className="course-group-meta">
                          已导出 {group.exportedCount}
                          {group.aiCount > 0 ? `（含 AI ${group.aiCount}）` : ''}
                          {group.emptyCount > 0 ? ` · 暂无转写 ${group.emptyCount}` : ''}
                          {group.pendingCount > 0 ? ` · 待导出 ${group.pendingCount}` : ''}
                        </span>
                      </button>
                      <button
                        type="button"
                        className="link-btn muted"
                        onClick={() => setSelectedCourse(group.courseTitle)}
                      >
                        仅看此课
                      </button>
                    </div>

                    {!isCollapsed && (
                      <div className="lesson-list">
                        {group.sessions.map((session) => renderLessonRow(session))}
                      </div>
                    )}
                  </section>
                );
              })}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
