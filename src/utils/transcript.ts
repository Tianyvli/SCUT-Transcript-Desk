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
