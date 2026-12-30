import {
  Check,
  Columns2,
  Copy,
  Download,
  FileAudio,
  FileStack,
  FileText,
  FolderOpen,
  Layers,
  RefreshCw,
  Search,
  Sparkles,
  X
} from 'lucide-react';
import { Fragment, useEffect, useMemo, useState } from 'react';
import type { AsrProgressPayload, ExportedFileEntry, TranscriptDocument } from '../types';
import { formatBytes } from '../utils/format';
import { cleanDuplicateLines, renderMarkdown, renderPlainText } from '../utils/transcript';

interface ReaderViewProps {
  files: ExportedFileEntry[];
  activePath: string | null;
  document: TranscriptDocument | null;
  loadingDoc: boolean;
  asrProgress: AsrProgressPayload;
  taskRunning: boolean;
  onSelectFile: (relativePath: string) => void;
  onRefreshFiles: () => void;
  onOpenLocalImport: () => void;
  onCancelTask: () => void;
  onRevealInExplorer: (relativePath?: string | null) => void;
  onExportFormatted: (content: string, defaultName: string, ext: 'md' | 'txt') => void;
  onExportCourseMerged: (courseTitle: string, relativePaths: string[]) => void;
  onNotify: (msg: string) => void;
}

function highlightText(text: string, keyword: string) {
  if (!keyword) return text;
  const escaped = keyword.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const parts = text.split(new RegExp(`(${escaped})`, 'gi'));
  return parts.map((part, i) =>
    part.toLowerCase() === keyword.toLowerCase() ? (
      <mark key={i} className="search-mark">
        {part}
      </mark>
    ) : (
      <Fragment key={i}>{part}</Fragment>
    )
  );
}

export function ReaderView({
  files,
  activePath,
  document,
  loadingDoc,
  asrProgress,
  taskRunning,
  onSelectFile,
  onRefreshFiles,
  onOpenLocalImport,
  onCancelTask,
  onRevealInExplorer,
  onExportFormatted,
  onExportCourseMerged,
  onNotify
}: ReaderViewProps) {
  const [selectedCourse, setSelectedCourse] = useState<string>('__ALL__');
  const [courseFilter, setCourseFilter] = useState('');
  const [lessonFilter, setLessonFilter] = useState('');
  const [focusReading, setFocusReading] = useState(false);
  const [cleanMode, setCleanMode] = useState(true);
  const [inDocQuery, setInDocQuery] = useState('');
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  useEffect(() => {
    setInDocQuery('');
  }, [activePath]);

  const courseDirectories = useMemo(() => {
    const map = new Map<string, ExportedFileEntry[]>();
    for (const file of files) {
      const list = map.get(file.courseTitle) ?? [];
      list.push(file);
      map.set(file.courseTitle, list);
    }
    return [...map.entries()]
      .map(([courseTitle, items]) => ({
        courseTitle,
        items,
        latestDate: items[0]?.courseDate ?? ''
      }))
      .sort((a, b) => a.courseTitle.localeCompare(b.courseTitle, 'zh-CN'));
  }, [files]);

  // Keep primary course directory aligned when jumping from CoursesView or opening initial file
  useEffect(() => {
    if (!activePath) return;
    const activeEntry = files.find((f) => f.relativePath === activePath);
    if (activeEntry && selectedCourse !== '__ALL__' && selectedCourse !== activeEntry.courseTitle) {
      setSelectedCourse(activeEntry.courseTitle);
    } else if (activeEntry && selectedCourse === '__ALL__' && courseDirectories.length > 0) {
      setSelectedCourse(activeEntry.courseTitle);
    }
  }, [activePath, files, courseDirectories.length]);

  const visibleCourses = useMemo(() => {
    const q = courseFilter.trim().toLowerCase();
    if (!q) return courseDirectories;
    return courseDirectories.filter((c) => c.courseTitle.toLowerCase().includes(q));
  }, [courseDirectories, courseFilter]);

  const selectedCourseAllFiles = useMemo(() => {
    if (selectedCourse === '__ALL__') return [];
    return files.filter((f) => f.courseTitle === selectedCourse);
  }, [files, selectedCourse]);

  const scopedFiles = useMemo(() => {
    const base =
      selectedCourse === '__ALL__'
        ? files
        : files.filter((f) => f.courseTitle === selectedCourse);
    const q = lessonFilter.trim().toLowerCase();
    if (!q) return base;
    return base.filter(
      (f) =>
        f.fileName.toLowerCase().includes(q) ||
        f.courseTitle.toLowerCase().includes(q) ||
        (f.courseDate ?? '').includes(q) ||
        (f.subId ?? '').includes(q)
    );
  }, [files, selectedCourse, lessonFilter]);

  const handleSelectCourse = (courseTitle: string) => {
    setSelectedCourse(courseTitle);
    setLessonFilter('');
    if (courseTitle !== '__ALL__') {
      const group = courseDirectories.find((c) => c.courseTitle === courseTitle);
      if (group && group.items.length > 0) {
        const alreadyInCourse = group.items.some((f) => f.relativePath === activePath);
        if (!alreadyInCourse) {
          onSelectFile(group.items[0].relativePath);
        }
      }
    }
  };

  const cleanedResult = useMemo(() => {
    if (!document) return { lines: [], removedCount: 0 };
    return cleanDuplicateLines(document.lines);
  }, [document]);

  const displayedLines = useMemo(() => {
    if (!document) return [];
    const base = cleanMode ? cleanedResult.lines : document.lines;
    const q = inDocQuery.trim().toLowerCase();
    if (!q) return base;
    return base.filter((line) => line.text.toLowerCase().includes(q) || line.timestamp.includes(q));
  }, [document, cleanMode, cleanedResult, inDocQuery]);

  const handleCopy = async (kind: 'plain' | 'md') => {
    if (!document) return;
    const content =
      kind === 'plain'
        ? renderPlainText(document, cleanMode)
        : renderMarkdown(document, cleanMode, true);
    try {
      await navigator.clipboard.writeText(content);
      setCopiedKey(kind);
      onNotify(kind === 'plain' ? '已复制去时间戳纯文本（适合直接整理笔记）' : '已复制 Markdown 讲义');
      setTimeout(() => setCopiedKey(null), 1800);
    } catch {
      onNotify('复制失败，请使用导出文件功能');
    }
  };

  return (
    <div className={`reader-layout ${focusReading ? 'focus-mode' : ''}`}>
      {!focusReading && (
        <>
          <aside className="reader-course-col" aria-label="阅读课程一级目录">
            <div className="reader-col-head">
              <h2>课程 ({courseDirectories.length})</h2>
              <div className="tree-head-actions">
                <button
                  type="button"
                  className="icon-btn-subtle"
                  title="导入本地音视频进行 AI 转写"
                  disabled={taskRunning}
                  onClick={onOpenLocalImport}
                >
                  <FileAudio size={14} />
                </button>
                <button
                  type="button"
                  className="icon-btn-subtle"
                  title="打开输出根目录"
                  onClick={() => onRevealInExplorer(null)}
                >
                  <FolderOpen size={14} />
                </button>
                <button
                  type="button"
                  className="icon-btn-subtle"
                  title="刷新文档列表"
                  onClick={onRefreshFiles}
                >
                  <RefreshCw size={14} />
                </button>
              </div>
            </div>

            <div className="reader-tree-search">
              <Search size={13} />
              <input
                type="text"
                placeholder="筛选课程..."
                value={courseFilter}
                onChange={(e) => setCourseFilter(e.target.value)}
              />
              {courseFilter && (
                <button
                  type="button"
                  className="icon-btn-subtle"
                  onClick={() => setCourseFilter('')}
                >
                  <X size={12} />
                </button>
              )}
            </div>

            <div className="reader-col-list">
              <button
                type="button"
                className={`reader-dir-item ${selectedCourse === '__ALL__' ? 'active' : ''}`}
                onClick={() => handleSelectCourse('__ALL__')}
              >
                <Layers size={13.5} />
                <span className="reader-dir-name">全部文档</span>
                <span className="reader-dir-count">{files.length}</span>
              </button>

              <div className="courses-nav-divider" />

              {visibleCourses.length === 0 ? (
                <div className="empty-inline">
                  {files.length === 0 ? '暂无导出课程' : '无匹配课程'}
                </div>
              ) : (
                visibleCourses.map((course) => {
                  const active = selectedCourse === course.courseTitle;
                  return (
                    <button
                      key={course.courseTitle}
                      type="button"
                      className={`reader-dir-item ${active ? 'active' : ''}`}
                      onClick={() => handleSelectCourse(course.courseTitle)}
                    >
                      <span className="reader-dir-name" title={course.courseTitle}>
                        {course.courseTitle}
                      </span>
                      <span className="reader-dir-count">{course.items.length}</span>
                    </button>
                  );
                })
              )}
            </div>
          </aside>

          <aside className="reader-lesson-col" aria-label="课次文档二级目录">
            <div className="reader-col-head">
              <h2 title={selectedCourse === '__ALL__' ? '全部文档' : selectedCourse}>
                {selectedCourse === '__ALL__' ? '全部课次' : selectedCourse}
              </h2>
              <span className="col-count-pill">{scopedFiles.length}</span>
            </div>

            {selectedCourse !== '__ALL__' && selectedCourseAllFiles.length > 0 && (
              <div className="merge-course-bar">
                <button
                  type="button"
                  className="btn-xs merge-course-btn full"
                  title={`将《${selectedCourse}》全部 ${selectedCourseAllFiles.length} 节课合并为一份 Markdown 文档`}
                  onClick={() =>
                    onExportCourseMerged(
                      selectedCourse,
                      selectedCourseAllFiles.map((f) => f.relativePath)
                    )
                  }
                >
                  <FileStack size={13.5} />
                  <span>合并导出全课 MD ({selectedCourseAllFiles.length} 节)</span>
                </button>
              </div>
            )}

            <div className="reader-tree-search">
              <Search size={13} />
              <input
                type="text"
                placeholder="筛选日期或 ID..."
                value={lessonFilter}
                onChange={(e) => setLessonFilter(e.target.value)}
              />
              {lessonFilter && (
                <button
                  type="button"
                  className="icon-btn-subtle"
                  onClick={() => setLessonFilter('')}
                >
                  <X size={12} />
                </button>
              )}
            </div>

            <div className="reader-col-list">
              {scopedFiles.length === 0 ? (
                <div className="empty-inline">
                  {files.length === 0 ? '输出目录中还没有转写文件。' : '没有匹配的课次。'}
                </div>
              ) : (
                scopedFiles.map((item) => {
                  const isActive = item.relativePath === activePath;
                  return (
                    <button
                      key={item.relativePath}
                      type="button"
                      className={`lesson-doc-item ${isActive ? 'active' : ''}`}
                      onClick={() => onSelectFile(item.relativePath)}
                    >
                      <div className="lesson-doc-top">
                        <span className="lesson-doc-date">
                          {item.courseDate || item.fileName.replace(/\.txt$/i, '')}
                        </span>
                        <span className="lesson-doc-size">{formatBytes(item.size)}</span>
                      </div>
                      <span className="lesson-doc-sub" title={item.fileName}>
                        {selectedCourse === '__ALL__'
                          ? item.courseTitle
                          : item.subId
                            ? `课次 ID ${item.subId}`
                            : item.fileName.replace(/\.txt$/i, '')}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </aside>
        </>
      )}

      <section className="reader-pane">
        {asrProgress.running && (
          <div className="reader-asr-strip">
            <div className="asr-banner-top">
              <div className="asr-banner-left">
                <span className="asr-stage-pill">
                  <Sparkles size={11.5} />
                  AI 转写中
                </span>
                <span className="asr-banner-title">
                  {asrProgress.currentTitle ? `${asrProgress.currentTitle} · ` : ''}
                  {asrProgress.message}
                </span>
              </div>
              <div className="asr-banner-right">
                <span className="asr-percent">{asrProgress.percent}%</span>
                <button type="button" className="btn-xs ghost" onClick={onCancelTask}>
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
            {asrProgress.prefetchMessage && (
              <div className="asr-prefetch-line">
                <span className="asr-prefetch-pill">后台预提取</span>
                <span className="asr-prefetch-text" title={asrProgress.prefetchTitle || ''}>
                  {asrProgress.prefetchTitle ? `${asrProgress.prefetchTitle} · ` : ''}
                  {asrProgress.prefetchMessage}
                </span>
              </div>
            )}
          </div>
        )}
        {!activePath ? (
          <div className="empty-state">
            <FileText size={32} strokeWidth={1.6} />
            <h3>选择一节课开始阅读</h3>
            <p>支持二级目录快速切换、去重整理阅读、正文关键词搜索与一键导出 Markdown。</p>
          </div>
        ) : loadingDoc || !document ? (
          <div className="empty-state">
            <RefreshCw size={24} className="spin" />
            <p>正在读取转写文本...</p>
          </div>
        ) : (
          <>
            <header className="reader-doc-header">
              <div className="reader-doc-title-row">
                <div className="reader-title-with-toggle">
                  <button
                    type="button"
                    className={`icon-btn-subtle focus-toggle ${focusReading ? 'active' : ''}`}
                    title={focusReading ? '显示文档目录' : '收起文档目录（专注阅读）'}
                    onClick={() => setFocusReading((v) => !v)}
                  >
                    <Columns2 size={15} />
                  </button>
                  <div>
                    <h2>{document.courseTitle || '课堂转写'}</h2>
                    <p className="reader-doc-meta">
                      {[
                        document.courseDate,
                        document.subTitle,
                        document.subId ? `ID ${document.subId}` : ''
                      ]
                        .filter(Boolean)
                        .join(' · ')}
                    </p>
                  </div>
                </div>
                <div className="reader-doc-actions">
                  <button
                    type="button"
                    className="btn-xs secondary"
                    onClick={() => handleCopy('plain')}
                    title="复制去时间戳分段文本，方便粘贴到笔记或 AI 总结"
                  >
                    {copiedKey === 'plain' ? <Check size={13} /> : <Copy size={13} />}
                    <span>复制纯文本</span>
                  </button>
                  <button
                    type="button"
                    className="btn-xs secondary"
                    onClick={() => {
                      const base = `${document.courseDate || 'course'}_${document.courseTitle || 'transcript'}`;
                      onExportFormatted(renderMarkdown(document, cleanMode, true), `${base}.md`, 'md');
                    }}
                  >
                    <Download size={13} />
                    <span>导出 MD</span>
                  </button>
                  <button
                    type="button"
                    className="btn-xs ghost"
                    onClick={() => onRevealInExplorer(document.relativePath)}
                    title="在 Windows 资源管理器中选中该文件"
                  >
                    <FolderOpen size={13} />
                    <span>定位文件</span>
                  </button>
                </div>
              </div>

              <div className="reader-doc-toolbar">
                <div className="segmented compact">
                  <button
                    type="button"
                    className={cleanMode ? 'active' : ''}
                    onClick={() => setCleanMode(true)}
                  >
                    <Sparkles size={12} />
                    <span>
                      去重整理
                      {cleanedResult.removedCount > 0 ? ` (-${cleanedResult.removedCount})` : ''}
                    </span>
                  </button>
                  <button
                    type="button"
                    className={!cleanMode ? 'active' : ''}
                    onClick={() => setCleanMode(false)}
                  >
                    原始全文 ({document.lines.length})
                  </button>
                </div>

                <div className="search-input compact">
                  <Search size={13} />
                  <input
                    type="text"
                    placeholder="在本节转写中搜索关键词..."
                    value={inDocQuery}
                    onChange={(e) => setInDocQuery(e.target.value)}
                  />
                  {inDocQuery && (
                    <>
                      <span className="search-count">{displayedLines.length} 条匹配</span>
                      <button
                        type="button"
                        className="icon-btn-subtle"
                        onClick={() => setInDocQuery('')}
                      >
                        <X size={12} />
                      </button>
                    </>
                  )}
                </div>
              </div>
            </header>

            <div className="reader-scroll">
              <article className="transcript-article">
                {displayedLines.length === 0 ? (
                  <div className="empty-inline">未找到包含“{inDocQuery}”的语句。</div>
                ) : (
                  displayedLines.map((line, index) => (
                    <div key={`${line.timestamp}-${index}`} className="transcript-row">
                      <span className="ts-col">{line.timestamp || '——'}</span>
                      <p className="text-col">{highlightText(line.text, inDocQuery.trim())}</p>
                    </div>
                  ))
                )}
              </article>
            </div>
          </>
        )}
      </section>
    </div>
  );
}
