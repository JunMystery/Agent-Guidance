import { t } from './i18n/index.js';

export function timeAgo(ts) {
  const sec = Math.floor((Date.now() / 1000) - ts);
  if (sec < 60) return t('time.s_ago', { sec });
  if (sec < 3600) return t('time.m_ago', { min: Math.floor(sec / 60) });
  if (sec < 86400) return t('time.h_ago', { hr: Math.floor(sec / 3600) });
  return t('time.d_ago', { day: Math.floor(sec / 86400) });
}

const TOKEN_UNITS = [
  { divisor: 1e12, suffix: 'T' },
  { divisor: 1e9, suffix: 'B' },
  { divisor: 1e6, suffix: 'M' },
  { divisor: 1e3, suffix: 'K' },
];

export function fmtTokens(n) {
  const num = Number(n);
  if (!num || !Number.isFinite(num)) return '0';
  const sign = num < 0 ? '-' : '';
  const abs = Math.abs(num);
  if (abs < 1000) return sign + String(Math.round(abs));
  for (let i = 0; i < TOKEN_UNITS.length; i++) {
    const { divisor, suffix } = TOKEN_UNITS[i];
    if (abs >= divisor) {
      const scaled = abs / divisor;
      if (scaled >= 999.95 && i > 0) {
        return sign + (abs / TOKEN_UNITS[i - 1].divisor).toFixed(1) + TOKEN_UNITS[i - 1].suffix;
      }
      return sign + scaled.toFixed(1) + suffix;
    }
  }
  return sign + String(Math.round(abs));
}

export function fmtPct(n) {
  return (n || 0).toFixed(1) + '%';
}

export function fmtDuration(sec) {
  if (sec < 60) return sec + 's';
  if (sec < 3600) return Math.floor(sec / 60) + 'm ' + (sec % 60) + 's';
  if (sec < 86400) return Math.floor(sec / 3600) + 'h ' + Math.floor((sec % 3600) / 60) + 'm';
  return Math.floor(sec / 86400) + 'd ' + Math.floor((sec % 86400) / 3600) + 'h';
}

export function savingsBadge(saved, orig) {
  const pct = orig ? ((saved / orig) * 100).toFixed(1) : '0.0';
  const pctNum = parseFloat(pct);
  const badgeClass = pctNum > 50 ? 'badge green' : (pctNum > 20 ? 'badge' : 'badge red');
  return { pct, badgeClass };
}
