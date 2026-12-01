import {
  BookOpen,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  Download,
  FileWarning,
  Layers,
  MicOff,
  RefreshCw,
  RotateCw,
  Search,
  X
} from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import type { CourseSession, SyncProgressPayload } from '../types';
import { formatDateTime } from '../utils/format';

interface CoursesViewProps {
  courses: CourseSession[];
  startDate: string;
  endDate: string;
  taskRunning: boolean;
  progress: SyncProgressPayload;
  onScanCourses: () => void;
  onCancel: () => void;
  onExportSelected: (sessions: CourseSession[], forceOverwrite: boolean) => void;
  onOpenInReader: (relativePath: string) => void;
}

interface CourseSummary {
  courseTitle: string;
  sessions: CourseSession[];
  exportedCount: number;
  pendingCount: number;
  emptyCount: number;
}

type StatusFilter = 'all' | 'pending' | 'empty' | 'exported';

function isPendingStatus(status: CourseSession['exportStatus']) {
  return status === 'pending' || status === 'missing_file';
}

export function CoursesView({
  courses,
  startDate,
  endDate,
  taskRunning,
  progress,
  onScanCourses,
  onCancel,
  onExportSelected,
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
        exportedCount: sessions.filter((s) => s.exportStatus === 'exported').length,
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
    let pending = 0;
    let empty = 0;
    for (const s of scopedSessions) {
      if (s.exportStatus === 'exported') exported += 1;
      else if (s.exportStatus === 'empty_last_time') empty += 1;
      else pending += 1;
    }
    return { total: scopedSessions.length, exported, pending, empty };
  }, [scopedSessions]);

  const filteredSessions = useMemo(() => {
    const q = lessonQuery.trim().toLowerCase();
    return scopedSessions.filter((session) => {
      if (statusFilter === 'exported' && session.exportStatus !== 'exported') return false;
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
        exportedCount: sessions.filter((s) => s.exportStatus === 'exported').length,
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

  const renderLessonRow = (session: CourseSession) => {
    const checked = selectedIds.has(session.subId);
    const isEmpty = session.exportStatus === 'empty_last_time';
    const isExported = session.exportStatus === 'exported';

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
          {isExported && (
            <>
              <CheckCircle2 size={12} /> 已导出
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
        <span className="lesson-time" title={isEmpty ? '上次检测时间' : '最近导出时间'}>
          {session.exportedAt
            ? `${formatDateTime(session.exportedAt)}${isEmpty ? ' 检测' : ''}`
            : ''}
        </span>
        <div className="lesson-actions">
          {isExported && session.exportedFile && (
            <button
              type="button"
              className="link-btn"
              onClick={() => onOpenInReader(session.exportedFile!)}
            >
              阅读
            </button>
          )}
          <button
            type="button"
            className="link-btn muted"
            disabled={taskRunning}
            onClick={() => onExportSelected([session], isExported)}
          >
            {isExported ? '重拉' : isEmpty ? '重试' : '导出'}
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
              时间范围 {startDate} 至 {endDate}，按课程二级目录浏览并管理各节转写状态。
            </p>
          </div>
          <div className="header-actions">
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
          {taskRunning && (
            <div className="selection-bar">
              <span>{progress.message || '正在并发扫描账号课表...'}</span>
              <button type="button" className="btn-xs ghost" onClick={onCancel}>
                取消
              </button>
            </div>
          )}
          <div className="empty-state">
            <BookOpen size={32} strokeWidth={1.6} />
            <h3>{taskRunning ? '正在拉取课表数据...' : '尚未加载当前时间段的课表'}</h3>
            <p>
              {taskRunning
                ? progress.message || '正在校验会话并并发扫描所选日期范围内的已结束课次。'
                : `点击下方按钮即可并发扫描 ${startDate} 至 ${endDate} 的账号课表；如未登录将自动弹出官方登录窗。`}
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

  const allTotalExported = courses.filter((c) => c.exportStatus === 'exported').length;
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
              共 {scopeCounts.total} 节 · 已导出 {scopeCounts.exported} · 暂无转写 {scopeCounts.empty} · 待导出 {scopeCounts.pending}
            </p>
          </div>
          <div className="header-actions">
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

        <div className="view-body">
          {taskRunning && (
            <div className="selection-bar">
              <span>{progress.message || '正在处理课次任务...'}</span>
              <button type="button" className="btn-xs ghost" onClick={onCancel}>
                取消
              </button>
            </div>
          )}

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
                勾选无转写重试
              </button>
            ) : null}
          </div>

          {selectedSessions.length > 0 && (
            <div className="selection-bar">
              <span>已勾选 {selectedSessions.length} 节课次</span>
              <div className="selection-actions">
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
                  <span>强制重新拉取</span>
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
