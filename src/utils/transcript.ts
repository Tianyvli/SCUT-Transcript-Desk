import type { TranscriptDocument, TranscriptLine } from '../types';

function normalizeForCompare(text: string): string {
  return text
    .toLowerCase()
    .replace(/[\s，。！？、；：“”‘’（）()【】\[\],.!?;:'"`~\-—…]/g, '');
}

function bigramContainment(shorter: string, longer: string): number {
  if (!shorter || !longer) return 0;
  if (longer.includes(shorter)) return 1;
  if (shorter.length < 4) return 0;
  const longerBigrams = new Set<string>();
  for (let i = 0; i < longer.length - 1; i += 1) {
    longerBigrams.add(longer.slice(i, i + 2));
  }
  let hits = 0;
  const total = shorter.length - 1;
  for (let i = 0; i < total; i += 1) {
    if (longerBigrams.has(shorter.slice(i, i + 2))) hits += 1;
  }
  return hits / total;
}

/**
 * Collapses redundant dual-stream / streaming partial ASR lines that share the
 * same or nearly adjacent timestamps while preserving original timestamps and order.
 */
export function cleanDuplicateLines(lines: TranscriptLine[]): {
  lines: TranscriptLine[];
  removedCount: number;
} {
  if (lines.length <= 1) return { lines, removedCount: 0 };

  const result: TranscriptLine[] = [];
  let removedCount = 0;

  for (const current of lines) {
    const curNorm = normalizeForCompare(current.text);
    if (!curNorm) {
      removedCount += 1;
      continue;
    }

    const prev = result[result.length - 1];
    if (!prev) {
      result.push(current);
      continue;
    }

    const timeDiff = Math.abs(current.seconds - prev.seconds);
    const prevNorm = normalizeForCompare(prev.text);

    // Within 10 seconds window, collapse partial/overlapping dual-stream ASR lines
    if (timeDiff <= 10) {
      if (curNorm === prevNorm) {
        if (current.text.length > prev.text.length) {
          result[result.length - 1] = current;
        }
        removedCount += 1;
        continue;
      }

      if (curNorm.length >= prevNorm.length && bigramContainment(prevNorm, curNorm) >= 0.72) {
        result[result.length - 1] = current;
        removedCount += 1;
        continue;
      }

      if (prevNorm.length > curNorm.length && bigramContainment(curNorm, prevNorm) >= 0.72) {
        removedCount += 1;
        continue;
      }
    }

    result.push(current);
  }

  return { lines: result, removedCount };
}

export function renderPlainText(doc: TranscriptDocument, clean: boolean): string {
  const source = clean ? cleanDuplicateLines(doc.lines).lines : doc.lines;
  const header = [
    `课程：${doc.courseTitle || '未命名课程'}`,
    doc.subTitle ? `课次：${doc.subTitle}` : '',
    doc.courseDate ? `日期：${doc.courseDate}` : ''
  ]
    .filter(Boolean)
    .join(' | ');

  // Group paragraphs every ~5 minutes or ~6 sentences for comfortable pasting into LLMs / notes
  const paragraphs: string[] = [];
  let buffer: string[] = [];
  let lastSec = source[0]?.seconds ?? 0;

  for (const line of source) {
    if (buffer.length >= 6 || (buffer.length > 0 && line.seconds - lastSec > 90)) {
      paragraphs.push(buffer.join(' '));
      buffer = [];
    }
    buffer.push(line.text);
    lastSec = line.seconds;
  }
  if (buffer.length) paragraphs.push(buffer.join(' '));

  return `${header}\n\n${paragraphs.join('\n\n')}\n`;
}

export function renderMarkdown(doc: TranscriptDocument, clean: boolean, includeTimestamps = true): string {
  const source = clean ? cleanDuplicateLines(doc.lines).lines : doc.lines;
  const title = doc.courseTitle || '未命名课程';
  const meta: string[] = [];
  if (doc.subTitle) meta.push(`- **课次**：${doc.subTitle}`);
  if (doc.courseDate) meta.push(`- **日期**：${doc.courseDate}`);
  if (doc.subId) meta.push(`- **课次 ID**：\`${doc.subId}\``);
  meta.push(`- **视图**：${clean ? '智能去重整理' : '原始识别记录'}`);

  const body = source
    .map((line) =>
      includeTimestamps && line.timestamp
        ? `- \`${line.timestamp}\` ${line.text}`
        : line.text
    )
    .join('\n');

  return `# ${title}\n\n${meta.join('\n')}\n\n## 课堂语音转写\n\n${body}\n`;
}

export interface MergedCourseMarkdownOptions {
  courseTitle: string;
  order: 'asc' | 'desc';
  clean: boolean;
  includeTimestamps: boolean;
  includeToc: boolean;
}

function groupLinesIntoParagraphs(lines: TranscriptLine[]): string[] {
  const paragraphs: string[] = [];
  let buffer: string[] = [];
  let lastSec = lines[0]?.seconds ?? 0;

  for (const line of lines) {
    if (buffer.length >= 6 || (buffer.length > 0 && line.seconds - lastSec > 90)) {
      paragraphs.push(buffer.join(' '));
      buffer = [];
    }
    buffer.push(line.text);
    lastSec = line.seconds;
  }
  if (buffer.length) paragraphs.push(buffer.join(' '));
  return paragraphs;
}

function formatLocalNow(): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatLessonHeadingLabel(doc: TranscriptDocument): string {
  const dateStr = doc.courseDate || '未知日期';
  const rawSub = (doc.subTitle || '').trim();
  if (!rawSub || rawSub === dateStr) return dateStr;
  if (doc.courseDate && rawSub.startsWith(doc.courseDate)) {
    const rest = rawSub.slice(doc.courseDate.length).replace(/^[\s·\-_/]+/, '');
    return rest ? `${dateStr} ${rest}` : dateStr;
  }
  return `${dateStr} · ${rawSub}`;
}

export function renderMergedCourseMarkdown(
  docs: TranscriptDocument[],
  options: MergedCourseMarkdownOptions
): { content: string; totalRemoved: number; totalLines: number } {
  const sorted = [...docs].sort((a, b) => {
    const cmp =
      (a.courseDate || '').localeCompare(b.courseDate || '') ||
      (a.subId || '').localeCompare(b.subId || '', undefined, { numeric: true }) ||
      a.relativePath.localeCompare(b.relativePath);
    return options.order === 'asc' ? cmp : -cmp;
  });

  let totalRemoved = 0;
  let totalLines = 0;
  const prepared = sorted.map((doc) => {
    if (options.clean) {
      const cleaned = cleanDuplicateLines(doc.lines);
      totalRemoved += cleaned.removedCount;
      totalLines += cleaned.lines.length;
      return { doc, lines: cleaned.lines };
    }
    totalLines += doc.lines.length;
    return { doc, lines: doc.lines };
  });

  const dates = sorted
    .map((d) => d.courseDate)
    .filter((d): d is string => Boolean(d))
    .sort();
  const dateRangeText =
    dates.length > 1
      ? `${dates[0]} 至 ${dates[dates.length - 1]}`
      : dates[0] || '未知';

  const parts: string[] = [];
  parts.push(`# ${options.courseTitle} · 课程转写合集`);
  parts.push('');
  parts.push(`- **课程名称**：${options.courseTitle}`);
  parts.push(`- **合并课次**：${sorted.length} 节`);
  parts.push(`- **日期跨度**：${dateRangeText}`);
  parts.push(
    `- **整理方式**：${
      options.clean
        ? `智能去重整理（共折叠 ${totalRemoved} 条重叠片段）`
        : '原始识别全文'
    }`
  );
  parts.push(
    `- **正文格式**：${
      options.includeTimestamps ? '保留时间戳逐条列表' : '去时间戳自然分段'
    }`
  );
  parts.push(`- **导出时间**：${formatLocalNow()}`);

  if (options.includeToc && prepared.length > 0) {
    parts.push('');
    parts.push('## 课次目录');
    parts.push('');
    prepared.forEach(({ doc }, idx) => {
      const n = idx + 1;
      parts.push(`${n}. [第 ${n} 讲 · ${formatLessonHeadingLabel(doc)}](#lesson-${n})`);
    });
  }

  prepared.forEach(({ doc, lines }, idx) => {
    const n = idx + 1;

    parts.push('');
    parts.push('---');
    parts.push('');
    parts.push(`<a id="lesson-${n}"></a>`);
    parts.push(`## 第 ${n} 讲 · ${formatLessonHeadingLabel(doc)}`);
    parts.push('');

    const metaBits = [
      doc.courseDate ? `日期：${doc.courseDate}` : '',
      doc.subId ? `课次 ID：\`${doc.subId}\`` : '',
      `共 ${lines.length} 条记录`
    ].filter(Boolean);
    parts.push(`> ${metaBits.join(' ｜ ')}`);
    parts.push('');

    if (lines.length === 0) {
      parts.push('_（本节暂无正文内容）_');
    } else if (options.includeTimestamps) {
      for (const line of lines) {
        parts.push(
          line.timestamp ? `- \`${line.timestamp}\` ${line.text}` : `- ${line.text}`
        );
      }
    } else {
      const paragraphs = groupLinesIntoParagraphs(lines);
      parts.push(paragraphs.join('\n\n'));
    }
  });

  parts.push('');
  return {
    content: `${parts.join('\n')}\n`,
    totalRemoved,
    totalLines
  };
}
