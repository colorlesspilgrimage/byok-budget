import type { OverspendingPolicy } from '../types';

/**
 * Parse a user-entered decimal string (e.g. "-1,234.56", "(25.10)", "40") into integer minor units.
 * Exact string arithmetic — never floating point. Returns null if invalid.
 */
export function parseMoneyToMinor(input: string): number | null {
  let s = input.trim().replace(/\s+/g, '').replace(/[$€£¥,]/g, '');
  if (!s) return null;
  let neg = false;
  if (s.startsWith('(') && s.endsWith(')')) {
    neg = true;
    s = s.slice(1, -1);
  }
  if (s.startsWith('-')) {
    neg = !neg;
    s = s.slice(1);
  } else if (s.startsWith('+')) {
    s = s.slice(1);
  }
  if (!/^\d*(\.\d*)?$/.test(s) || s === '.' || s === '') return null;
  const [wholePart, fracPart = ''] = s.split('.');
  if (fracPart.length > 2) return null;
  const whole = wholePart === '' ? '0' : wholePart;
  const frac = (fracPart + '00').slice(0, 2);
  const minor = Number(whole) * 100 + Number(frac);
  if (!Number.isSafeInteger(minor)) return null;
  return neg ? -minor : minor;
}

/** Unsigned magnitude parse (for transfer amounts which are positive magnitudes). */
export function parsePositiveMoneyToMinor(input: string): number | null {
  const v = parseMoneyToMinor(input);
  return v !== null && v > 0 ? v : null;
}

export function minorToDecimalString(minor: number): string {
  const sign = minor < 0 ? '-' : '';
  const abs = Math.abs(Math.trunc(minor));
  const whole = Math.floor(abs / 100);
  const frac = String(abs % 100).padStart(2, '0');
  return `${sign}${whole}.${frac}`;
}

export function formatMoneyMinor(minor: number, currencyCode = 'USD', showSign = false): string {
  const neg = minor < 0;
  const abs = Math.abs(Math.trunc(minor));
  const whole = Math.floor(abs / 100).toLocaleString('en-US');
  const frac = String(abs % 100).padStart(2, '0');
  const symbol =
    currencyCode === 'USD'
      ? '$'
      : currencyCode === 'EUR'
        ? '€'
        : currencyCode === 'GBP'
          ? '£'
          : '';
  const prefix = neg ? '-' : showSign && minor > 0 ? '+' : '';
  if (symbol) return `${prefix}${symbol}${whole}.${frac}`;
  return `${prefix}${whole}.${frac} ${currencyCode}`;
}

/** Compact plain format without currency symbol, for dense table cells. */
export function formatMinorPlain(minor: number): string {
  const neg = minor < 0;
  const abs = Math.abs(Math.trunc(minor));
  const whole = Math.floor(abs / 100).toLocaleString('en-US');
  const frac = String(abs % 100).padStart(2, '0');
  return `${neg ? '-' : ''}${whole}.${frac}`;
}

export function validateSplitAmounts(totalMinor: number, splitAmounts: number[]): string | null {
  if (splitAmounts.length === 0) return 'Add at least one split line';
  if (splitAmounts.some((a) => !Number.isSafeInteger(a))) {
    return 'Each split amount must be a valid amount';
  }
  const sum = splitAmounts.reduce((acc, v) => acc + v, 0);
  if (sum !== totalMinor) {
    return `Splits must sum to ${minorToDecimalString(totalMinor)} (currently ${minorToDecimalString(sum)})`;
  }
  return null;
}

export function isValidYm(ym: string): boolean {
  if (!/^\d{4}-(0[1-9]|1[0-2])$/.test(ym)) return false;
  return true;
}

export function validateYm(ym: string): void {
  if (!isValidYm(ym)) throw new Error(`month must be in YYYY-MM format, got '${ym}'`);
}

export function toMonthYm(month: string): string {
  return month.slice(0, 7);
}

export function shiftMonth(ymInput: string, delta: number): string {
  const ym = toMonthYm(ymInput);
  validateYm(ym);
  const y = Number(ym.slice(0, 4));
  const m = Number(ym.slice(5, 7));
  const total = y * 12 + (m - 1) + delta;
  const ny = Math.floor(total / 12);
  const nm = (total % 12) + 1;
  return `${String(ny).padStart(4, '0')}-${String(nm).padStart(2, '0')}`;
}

export function monthsBetweenInclusive(startYm: string, endYm: string): string[] {
  if (startYm > endYm) return [];
  const out: string[] = [];
  let cur = startYm;
  while (cur <= endYm && out.length <= 2400) {
    out.push(cur);
    if (cur === endYm) break;
    cur = shiftMonth(cur, 1);
  }
  return out;
}

export function currentYm(): string {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}`;
}

export function todayIsoDate(): string {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;
}

export function monthLabel(ymInput: string): string {
  const ym = toMonthYm(ymInput);
  validateYm(ym);
  const names = [
    'January',
    'February',
    'March',
    'April',
    'May',
    'June',
    'July',
    'August',
    'September',
    'October',
    'November',
    'December',
  ];
  return `${names[Number(ym.slice(5, 7)) - 1]} ${ym.slice(0, 4)}`;
}

export function isValidIsoDate(date: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) return false;
  const y = Number(date.slice(0, 4));
  const m = Number(date.slice(5, 7));
  const d = Number(date.slice(8, 10));
  if (m < 1 || m > 12 || d < 1) return false;
  const leap = (y % 4 === 0 && y % 100 !== 0) || y % 400 === 0;
  const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m - 1];
  return d <= days;
}

export function normalizePayeeName(name: string): string {
  return name.trim().toLowerCase().replace(/\s+/g, ' ');
}

export function isOverspendingPolicy(v: string): v is OverspendingPolicy {
  return v === 'subtract-from-next-month-to-budget' || v === 'rollover-negative';
}

export class MockIpcError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = 'MockIpcError';
    this.code = code;
  }
}
