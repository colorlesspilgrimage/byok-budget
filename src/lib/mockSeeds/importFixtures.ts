import type { CsvMapping, CsvPreset } from '../../types';

interface CsvPresetSpec {
  id: string;
  name: string;
  description: string;
  mapping: Omit<CsvMapping, 'presetId'>;
}

function defineCsvPreset(spec: CsvPresetSpec): CsvPreset {
  return { id: spec.id, name: spec.name, description: spec.description, mapping: { presetId: spec.id, ...spec.mapping } };
}

const CHASE: Omit<CsvMapping, 'presetId'> = {
  date: 'Transaction Date', payee: 'Description', amount: 'Amount', memo: 'Memo',
  dateFormat: 'MM/DD/YYYY', signConvention: 'positive_is_inflow',
};

/**
 * Preset table: each row is the declarative source of truth for a bank CSV layout.
 * `presetId` is filled from `id` by `defineCsvPreset`.
 */
export const MOCK_CSV_PRESETS: CsvPreset[] = [
  defineCsvPreset({ id: 'chase_checking', name: 'Chase Checking', description: 'Date, Description, Amount (negative = withdrawal)', mapping: CHASE }),
  defineCsvPreset({ id: 'chase_cc', name: 'Chase Credit Card', description: 'Transaction Date, Description, Amount (positive = purchase)', mapping: { ...CHASE, signConvention: 'positive_is_outflow' } }),
  defineCsvPreset({ id: 'amex', name: 'American Express', description: 'Date, Description, Amount (positive = charge)', mapping: { date: 'Date', payee: 'Description', amount: 'Amount', dateFormat: 'MM/DD/YYYY', signConvention: 'positive_is_outflow' } }),
  defineCsvPreset({ id: 'bofa', name: 'Bank of America', description: 'Date, Description, Amount (negative = debit)', mapping: { date: 'Date', payee: 'Description', amount: 'Amount', dateFormat: 'MM/DD/YYYY', signConvention: 'positive_is_inflow' } }),
  defineCsvPreset({ id: 'capital_one', name: 'Capital One', description: 'Transaction Date, Description, Debit and Credit columns', mapping: { date: 'Transaction Date', payee: 'Description', debit: 'Debit', credit: 'Credit', dateFormat: 'MM/DD/YYYY', signConvention: 'positive_is_inflow' } }),
  defineCsvPreset({ id: 'wells_fargo', name: 'Wells Fargo', description: 'Date, Description, Amount (negative = withdrawal)', mapping: { date: 'Date', payee: 'Description', amount: 'Amount', dateFormat: 'auto', signConvention: 'positive_is_inflow' } }),
  defineCsvPreset({ id: 'discover', name: 'Discover', description: 'Trans. Date, Description, Amount (positive = purchase)', mapping: { date: 'Trans. Date', payee: 'Description', amount: 'Amount', dateFormat: 'MM/DD/YYYY', signConvention: 'positive_is_outflow' } }),
  defineCsvPreset({ id: 'ynab', name: 'YNAB / SimpleFIN', description: 'Date, Payee, Outflow, Inflow (also maps Debit/Credit)', mapping: { date: 'Date', payee: 'Payee', memo: 'Memo', debit: 'Outflow', credit: 'Inflow', dateFormat: 'auto', signConvention: 'positive_is_inflow' } }),
  defineCsvPreset({ id: 'generic', name: 'Generic CSV', description: 'Auto-detect headers, delimiter, date format, and signs', mapping: { dateFormat: 'auto', signConvention: 'positive_is_inflow' } }),
];
