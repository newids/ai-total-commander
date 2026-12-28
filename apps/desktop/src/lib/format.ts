const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];

export function formatSize(n: number): string {
  let u = 0;
  while (n >= 1024 && u < UNITS.length - 1) {
    n /= 1024;
    u++;
  }
  return `${u === 0 || n >= 100 ? Math.round(n) : n.toFixed(1)} ${UNITS[u]}`;
}

const p2 = (n: number) => String(n).padStart(2, '0');

/** Fixed width so the date column lines up. */
export function formatDate(ms: number | null): string {
  if (ms === null) return '';
  const d = new Date(ms);
  return `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())} ${p2(d.getHours())}:${p2(d.getMinutes())}`;
}

export const errText = (e: unknown): string =>
  typeof e === 'string' ? e : e && typeof e === 'object' && 'message' in e ? String(e.message) : JSON.stringify(e);
