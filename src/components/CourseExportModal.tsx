import { Download, FileStack, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import type { MergedCourseMarkdownOptions } from '../utils/transcript';

export interface CourseExportTarget {
  courseTitle: string;
  relativePaths: string[];
}

interface CourseExportModalProps {
  target: CourseExportTarget | null;
  exporting: boolean;
  onClose: () => void;
  onConfirm: (options: MergedCourseMarkdownOptions) => void;
}

export function CourseExportModal({
  target,
  exporting,
  onClose,
  onConfirm
}: CourseExportModalProps) {
  const [order, setOrder] = useState<'asc' | 'desc'>('asc');
  const [clean, setClean] = useState(true);
  const [includeTimestamps, setIncludeTimestamps] = useState(false);
  const [includeToc, setIncludeToc] = useState(true);

  useEffect(() => {
    if (!target) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !exporting) onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [target, exporting, onClose]);

  if (!target) return null;

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onClick={() => {
        if (!exporting) onClose();
      }}
    >
      <div
        className="apple-sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="courseExportTitle"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="sheet-header">
          <div className="sheet-title-group">
            <span className="sheet-icon-badge" aria-hidden="true">
              <FileStack size={18} />
            </span>
            <div>
              <h2 id="courseExportTitle">合并导出课程 Markdown</h2>
              <p className="sheet-subtitle">
                《{target.courseTitle}》 · 共 {target.relativePaths.length} 节已导出课次
              </p>
            </div>
          </div>
          <button
            type="button"
            className="icon-btn-subtle"
            disabled={exporting}
            onClick={onClose}
            aria-label="关闭"
          >
            <X size={15} />
          </button>
        </div>

        <div className="apple-group sheet-options">
          <div className="apple-row sheet-row">
            <div className="row-label-col">
              <strong>课次顺序</strong>
              <span>按上课日期排列全部讲次</span>
            </div>
            <div className="segmented compact">
              <button
                type="button"
                className={order === 'asc' ? 'active' : ''}
                disabled={exporting}
                onClick={() => setOrder('asc')}
              >
                从早到晚
              </button>
              <button
                type="button"
                className={order === 'desc' ? 'active' : ''}
                disabled={exporting}
                onClick={() => setOrder('desc')}
              >
                从晚到早
              </button>
            </div>
          </div>

          <div className="apple-row sheet-row">
            <div className="row-label-col">
              <strong>文本整理</strong>
              <span>自动折叠同时间戳的重叠半句</span>
            </div>
            <div className="segmented compact">
              <button
                type="button"
                className={clean ? 'active' : ''}
                disabled={exporting}
                onClick={() => setClean(true)}
              >
                智能去重
              </button>
              <button
                type="button"
                className={!clean ? 'active' : ''}
                disabled={exporting}
                onClick={() => setClean(false)}
              >
                原始全文
              </button>
            </div>
          </div>

          <div className="apple-row sheet-row">
            <div className="row-label-col">
              <strong>正文格式</strong>
              <span>纯段落更适合复习阅读与 AI 总结</span>
            </div>
            <div className="segmented compact">
              <button
                type="button"
                className={!includeTimestamps ? 'active' : ''}
                disabled={exporting}
                onClick={() => setIncludeTimestamps(false)}
              >
                纯段落
              </button>
              <button
                type="button"
                className={includeTimestamps ? 'active' : ''}
                disabled={exporting}
                onClick={() => setIncludeTimestamps(true)}
              >
                带时间戳
              </button>
            </div>
          </div>

          <div className="apple-row sheet-row">
            <div className="row-label-col">
              <label htmlFor="mergedTocToggle">自动生成课次目录（TOC）</label>
              <span>顶部附带每节课的可点击锚点导航</span>
            </div>
            <label className="apple-switch">
              <input
                id="mergedTocToggle"
                type="checkbox"
                checked={includeToc}
                disabled={exporting}
                onChange={(e) => setIncludeToc(e.target.checked)}
              />
              <span className="switch-track" />
            </label>
          </div>
        </div>

        <div className="sheet-footer">
          <button
            type="button"
            className="btn secondary"
            disabled={exporting}
            onClick={onClose}
          >
            取消
          </button>
          <button
            type="button"
            className="btn primary"
            disabled={exporting}
            onClick={() =>
              onConfirm({
                courseTitle: target.courseTitle,
                order,
                clean,
                includeTimestamps,
                includeToc
              })
            }
          >
            <Download size={14.5} />
            <span>{exporting ? '正在合并导出...' : '选择位置并导出...'}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
