const esc = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

const CHO = 'ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ';
// Final consonants, split into [what stays, initial of the next syllable].
const JONG = ['', 'ㄱ', 'ㄲ', 'ㄱㅅ', 'ㄴ', 'ㄴㅈ', 'ㄴㅎ', 'ㄷ', 'ㄹ', 'ㄹㄱ', 'ㄹㅁ', 'ㄹㅂ', 'ㄹㅅ', 'ㄹㅌ', 'ㄹㅍ', 'ㄹㅎ', 'ㅁ', 'ㅂ', 'ㅂㅅ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];

const choRange = (c: string) => {
  const s = 0xac00 + CHO.indexOf(c) * 588;
  return `[${c}${String.fromCharCode(s)}-${String.fromCharCode(s + 587)}]`;
};

/**
 * Substring filter that keeps matching while a Hangul syllable is still being composed:
 * "ㅂ" → 보고서, "보" → 복사, "복" → 보고서. Consonants alone act as an initial-consonant search.
 */
export function quickFilter(query: string): RegExp {
  const chars = [...query.normalize('NFC')];
  const last = chars.length - 1;
  const src = chars.map((c, i) => {
    if (CHO.includes(c)) return choRange(c);
    const n = c.charCodeAt(0) - 0xac00;
    if (i !== last || n < 0 || n > 11171) return esc(c);
    const jong = n % 28;
    const open = c.charCodeAt(0) - jong;
    if (jong === 0) return `[${c}-${String.fromCharCode(open + 27)}]`;
    const parts = JONG[jong];
    const next = parts[parts.length - 1];
    const stays = parts.length > 1 ? JONG.indexOf(parts[0]) : 0;
    // "달" may still become "닭": include compound finals that start with this one.
    const finals = parts.length > 1 ? c : JONG.map((j, k) => (j.startsWith(parts) ? String.fromCharCode(open + k) : '')).join('');
    return `(?:[${finals}]|${String.fromCharCode(open + stays)}${choRange(next)})`;
  });
  return new RegExp(src.join(''), 'i');
}

/** "*.pdf; 보고서*" → anchored, case-insensitive. */
export function globs(pattern: string): RegExp {
  const alts = pattern.normalize('NFC').split(/[;,]/).map((s) => s.trim()).filter(Boolean)
    .map((g) => esc(g).replace(/\\\*/g, '.*').replace(/\\\?/g, '.'));
  return new RegExp(`^(?:${alts.join('|') || '(?!)'})$`, 'i');
}

/** Scores from here up are subsequence matches; below it the query occurs as typed. */
export const LOOSE = 100;

/** Lower is better, null is no match. */
export function fuzzy(query: string, text: string): number | null {
  const q = query.toLowerCase().replace(/\s+/g, '');
  const t = text.toLowerCase();
  const direct = t.indexOf(query.toLowerCase().trim());
  if (direct >= 0) return direct;
  let pos = -1;
  let score = LOOSE;
  for (const c of q) {
    const at = t.indexOf(c, pos + 1);
    if (at < 0) return null;
    score += at - pos;
    pos = at;
  }
  return score;
}
