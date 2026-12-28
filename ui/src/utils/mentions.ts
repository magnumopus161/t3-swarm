const MENTION_REGEX = /(^|[^A-Za-z0-9_])@([a-z0-9][a-z0-9_-]{0,23})/gi;

export type BodySegment =
  | { type: 'text'; value: string }
  | { type: 'mention'; target: string }
  | { type: 'code'; value: string };

export function parseMentions(text: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  MENTION_REGEX.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = MENTION_REGEX.exec(text)) !== null) {
    const name = match[2].toLowerCase();
    if (!seen.has(name)) {
      seen.add(name);
      out.push(name);
    }
  }
  return out;
}

export function tokenizeInlineBody(text: string): BodySegment[] {
  const segments: BodySegment[] = [];
  const parts = text.split(/(`[^`\n]+`)/g);
  for (const part of parts) {
    if (!part) continue;
    if (part.startsWith('`') && part.endsWith('`') && part.length >= 2) {
      segments.push({ type: 'code', value: part.slice(1, -1) });
      continue;
    }
    MENTION_REGEX.lastIndex = 0;
    let lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = MENTION_REGEX.exec(part)) !== null) {
      const lead = match[1];
      const target = match[2].toLowerCase();
      const mentionStart = match.index + lead.length;
      if (mentionStart > lastIndex) {
        segments.push({ type: 'text', value: part.slice(lastIndex, mentionStart) });
      }
      segments.push({ type: 'mention', target });
      lastIndex = mentionStart + 1 + match[2].length;
    }
    if (lastIndex < part.length) {
      segments.push({ type: 'text', value: part.slice(lastIndex) });
    }
  }
  return segments;
}

export interface ParsedBodyBlock {
  type: 'text' | 'code' | 'diff';
  content: string;
  lang?: string;
}

export function splitBodyBlocks(body: string): ParsedBodyBlock[] {
  const blocks: ParsedBodyBlock[] = [];
  const fenceRegex = /```([a-zA-Z0-9_-]*)\r?\n([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = fenceRegex.exec(body)) !== null) {
    if (match.index > lastIndex) {
      const text = body.slice(lastIndex, match.index);
      if (text.trim().length > 0) {
        blocks.push({ type: 'text', content: text });
      }
    }
    const lang = (match[1] || '').toLowerCase();
    const content = match[2];
    const isDiff =
      lang === 'diff' ||
      lang === 'patch' ||
      (/^(\+\+\+|---|@@ )/m.test(content) && /^[+-][^+-]/m.test(content));
    blocks.push({ type: isDiff ? 'diff' : 'code', content, lang: lang || undefined });
    lastIndex = fenceRegex.lastIndex;
  }
  if (lastIndex < body.length) {
    const tail = body.slice(lastIndex);
    if (tail.trim().length > 0 || blocks.length === 0) {
      blocks.push({ type: 'text', content: tail });
    }
  }
  return blocks;
}

export function extractActiveMentionQuery(text: string, cursorPos: number): string | null {
  const before = text.slice(0, cursorPos);
  const match = /(?:^|[\s(])@([a-z0-9_-]*)$/i.exec(before);
  return match ? match[1].toLowerCase() : null;
}
