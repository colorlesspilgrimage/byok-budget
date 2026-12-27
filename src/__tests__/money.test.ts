import { describe, expect, it } from 'vitest';
import {
  formatMinorPlain,
  formatMoneyMinor,
  minorToDecimalString,
  parseMoneyToMinor,
  parsePositiveMoneyToMinor,
  shiftMonth,
  validateSplitAmounts,
} from '../lib/money';

describe('money & month helpers', () => {
  it('parses decimal strings to exact integer cents', () => {
    expect(parseMoneyToMinor('0')).toBe(0);
    expect(parseMoneyToMinor('1')).toBe(100);
    expect(parseMoneyToMinor('12.3')).toBe(1230);
    expect(parseMoneyToMinor('12.34')).toBe(1234);
    expect(parseMoneyToMinor('-42.50')).toBe(-4250);
    expect(parseMoneyToMinor('$1,234.56')).toBe(123456);
    expect(parseMoneyToMinor('(15.00)')).toBe(-1500);
    expect(parseMoneyToMinor('0.01')).toBe(1);
    expect(parseMoneyToMinor('0.001')).toBeNull();
    expect(parseMoneyToMinor('abc')).toBeNull();
    expect(parseMoneyToMinor('')).toBeNull();
  });

  it('parses positive money only and formats cleanly', () => {
    expect(parsePositiveMoneyToMinor('10.00')).toBe(1000);
    expect(parsePositiveMoneyToMinor('0')).toBeNull();
    expect(parsePositiveMoneyToMinor('-5')).toBeNull();
    expect(minorToDecimalString(-12345)).toBe('-123.45');
    expect(formatMinorPlain(123456)).toBe('1,234.56');
    expect(formatMoneyMinor(-12345, 'USD')).toContain('123.45');
  });

  it('shifts months across year boundaries and validates split sums', () => {
    expect(shiftMonth('2027-12', 1)).toBe('2028-01');
    expect(shiftMonth('2027-01', -1)).toBe('2026-12');
    expect(validateSplitAmounts(-5000, [-3000, -2000])).toBeNull();
    expect(validateSplitAmounts(-5000, [-3000, -1000])).not.toBeNull();
  });
});
