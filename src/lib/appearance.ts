import { useSyncExternalStore } from 'react';

export type AccentShade =
  | 50
  | 100
  | 200
  | 300
  | 400
  | 500
  | 600
  | 700
  | 800
  | 900
  | 950;

export type AccentScale = Record<AccentShade, string>;

export interface AccentPreset {
  id: string;
  label: string;
  scale: AccentScale;
}

export interface AccentPreference {
  presetId: string;
  customHex?: string;
}

export interface AppearanceSnapshot {
  dark: boolean;
  accent: AccentPreference;
}

export const ACCENT_STORAGE_KEY = 'byok-accent';
export const THEME_STORAGE_KEY = 'byok-theme';

function scale(
  v50: string,
  v100: string,
  v200: string,
  v300: string,
  v400: string,
  v500: string,
  v600: string,
  v700: string,
  v800: string,
  v900: string,
  v950: string,
): AccentScale {
  return {
    50: v50,
    100: v100,
    200: v200,
    300: v300,
    400: v400,
    500: v500,
    600: v600,
    700: v700,
    800: v800,
    900: v900,
    950: v950,
  };
}

export const ACCENT_SHADES: AccentShade[] = [
  50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950,
];

export const ACCENT_PRESETS: AccentPreset[] = [
  {
    id: 'teal',
    label: 'Teal',
    scale: scale('#f0fdfa', '#ccfbf1', '#99f6e4', '#5eead4', '#2dd4bf', '#14b8a6', '#0d9488', '#0f766e', '#115e59', '#134e4a', '#042f2e'),
  },
  {
    id: 'cyan',
    label: 'Cyan',
    scale: scale('#ecfeff', '#cffafe', '#a5f3fc', '#67e8f9', '#22d3ee', '#06b6d4', '#0891b2', '#0e7490', '#155e75', '#164e63', '#083344'),
  },
  {
    id: 'blue',
    label: 'Blue',
    scale: scale('#eff6ff', '#dbeafe', '#bfdbfe', '#93c5fd', '#60a5fa', '#3b82f6', '#2563eb', '#1d4ed8', '#1e40af', '#1e3a8a', '#172554'),
  },
  {
    id: 'indigo',
    label: 'Indigo',
    scale: scale('#eef2ff', '#e0e7ff', '#c7d2fe', '#a5b4fc', '#818cf8', '#6366f1', '#4f46e5', '#4338ca', '#3730a3', '#312e81', '#1e1b4b'),
  },
  {
    id: 'violet',
    label: 'Violet',
    scale: scale('#f5f3ff', '#ede9fe', '#ddd6fe', '#c4b5fd', '#a78bfa', '#8b5cf6', '#7c3aed', '#6d28d9', '#5b21b6', '#4c1d95', '#2e1065'),
  },
  {
    id: 'fuchsia',
    label: 'Fuchsia',
    scale: scale('#fdf4ff', '#fae8ff', '#f5d0fe', '#f0abfc', '#e879f9', '#d946ef', '#c026d3', '#a21caf', '#86198f', '#701a75', '#4a044e'),
  },
  {
    id: 'rose',
    label: 'Rose',
    scale: scale('#fff1f2', '#ffe4e6', '#fecdd3', '#fda4af', '#fb7185', '#f43f5e', '#e11d48', '#be123c', '#9f1239', '#881337', '#4c0519'),
  },
  {
    id: 'orange',
    label: 'Orange',
    scale: scale('#fff7ed', '#ffedd5', '#fed7aa', '#fdba74', '#fb923c', '#f97316', '#ea580c', '#c2410c', '#9a3412', '#7c2d12', '#431407'),
  },
  {
    id: 'amber',
    label: 'Amber',
    scale: scale('#fffbeb', '#fef3c7', '#fde68a', '#fcd34d', '#fbbf24', '#f59e0b', '#d97706', '#b45309', '#92400e', '#78350f', '#451a03'),
  },
  {
    id: 'emerald',
    label: 'Emerald',
    scale: scale('#ecfdf5', '#d1fae5', '#a7f3d0', '#6ee7b7', '#34d399', '#10b981', '#059669', '#047857', '#065f46', '#064e3b', '#022c22'),
  },
];

const DEFAULT_ACCENT: AccentPreference = { presetId: 'teal' };
const DEFAULT_SCALE = ACCENT_PRESETS[0].scale;

export function isValidHexColor(value: unknown): value is string {
  return typeof value === 'string' && /^#[0-9a-fA-F]{6}$/.test(value);
}

function clamp01(n: number): number {
  return Math.min(1, Math.max(0, n));
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h: number;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [h * 60, s, l];
}

function hslToHex(h: number, s: number, l: number): string {
  const hue = ((h % 360) + 360) % 360;
  const sat = clamp01(s);
  const lig = clamp01(l);
  const c = (1 - Math.abs(2 * lig - 1)) * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = lig - c / 2;
  let r1 = 0;
  let g1 = 0;
  let b1 = 0;
  if (hue < 60) [r1, g1, b1] = [c, x, 0];
  else if (hue < 120) [r1, g1, b1] = [x, c, 0];
  else if (hue < 180) [r1, g1, b1] = [0, c, x];
  else if (hue < 240) [r1, g1, b1] = [0, x, c];
  else if (hue < 300) [r1, g1, b1] = [x, 0, c];
  else [r1, g1, b1] = [c, 0, x];
  const toByte = (v: number) => Math.round((v + m) * 255).toString(16).padStart(2, '0');
  return `#${toByte(r1)}${toByte(g1)}${toByte(b1)}`;
}

const CUSTOM_LIGHTNESS: Record<AccentShade, number> = {
  50: 0.975,
  100: 0.945,
  200: 0.88,
  300: 0.79,
  400: 0.66,
  500: 0.54,
  600: 0.46,
  700: 0.38,
  800: 0.3,
  900: 0.24,
  950: 0.15,
};

/** Build a full 50–950 Tailwind-style scale from a single custom hex color. */
export function customAccentScale(hex: string): AccentScale {
  if (!isValidHexColor(hex)) return DEFAULT_SCALE;
  const clean = hex.slice(1);
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  const [h, s] = rgbToHsl(r, g, b);
  const out = {} as AccentScale;
  for (const shade of ACCENT_SHADES) {
    const targetL = CUSTOM_LIGHTNESS[shade];
    const satFactor = shade <= 200 ? 0.8 : shade >= 800 ? 0.92 : 1;
    out[shade] = hslToHex(h, Math.min(0.96, s * satFactor), targetL);
  }
  return out;
}

export function resolveAccentScale(pref: AccentPreference): AccentScale {
  if (pref.presetId === 'custom' && isValidHexColor(pref.customHex)) {
    return customAccentScale(pref.customHex);
  }
  return ACCENT_PRESETS.find((p) => p.id === pref.presetId)?.scale ?? DEFAULT_SCALE;
}

export function normalizeAccentPreference(raw: unknown): AccentPreference {
  if (!raw || typeof raw !== 'object') return DEFAULT_ACCENT;
  const candidate = raw as Partial<AccentPreference>;
  if (candidate.presetId === 'custom' && isValidHexColor(candidate.customHex)) {
    return { presetId: 'custom', customHex: candidate.customHex.toLowerCase() };
  }
  if (ACCENT_PRESETS.some((p) => p.id === candidate.presetId)) {
    return { presetId: candidate.presetId as string };
  }
  return DEFAULT_ACCENT;
}

export function accentDisplayHex(pref: AccentPreference): string {
  return resolveAccentScale(pref)[600];
}

interface MinimalStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  clear(): void;
}

const MEM_STORE_KEY = Symbol.for('byok-budget.appearanceMemoryStorage');

function createMemoryStorage(): MinimalStorage {
  const map = new Map<string, string>();
  return {
    getItem: (k) => (map.has(k) ? map.get(k)! : null),
    setItem: (k, v) => { map.set(k, String(v)); },
    clear: () => { map.clear(); },
  };
}

export function getAppearanceStorage(): MinimalStorage {
  try {
    if (typeof window !== 'undefined' && window.localStorage) {
      // Verify real storage works (jsdom opaque origins / Node 26 global shadowing can yield undefined)
      getAppearanceStorage().getItem('__byok_probe__');
      return window.localStorage;
    }
  } catch {
    // fall through to in-memory fallback
  }
  const g = globalThis as Record<symbol, MinimalStorage | undefined>;
  if (!g[MEM_STORE_KEY]) g[MEM_STORE_KEY] = createMemoryStorage();
  return g[MEM_STORE_KEY]!;
}

function readStoredAccent(): AccentPreference {
  try {
    const raw = getAppearanceStorage().getItem(ACCENT_STORAGE_KEY);
    if (!raw) return DEFAULT_ACCENT;
    return normalizeAccentPreference(JSON.parse(raw));
  } catch {
    return DEFAULT_ACCENT;
  }
}

function readStoredDark(): boolean {
  try {
    return getAppearanceStorage().getItem(THEME_STORAGE_KEY) === 'dark';
  } catch {
    return false;
  }
}

function applyDom(snapshot: AppearanceSnapshot): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  root.classList.toggle('dark', snapshot.dark);
  root.style.colorScheme = snapshot.dark ? 'dark' : 'light';
  const scaleValues = resolveAccentScale(snapshot.accent);
  for (const shade of ACCENT_SHADES) {
    root.style.setProperty(`--accent-${shade}`, scaleValues[shade]);
  }
  root.dataset.accent = snapshot.accent.presetId;
}

let currentSnapshot: AppearanceSnapshot = {
  dark: readStoredDark(),
  accent: readStoredAccent(),
};
applyDom(currentSnapshot);

const listeners = new Set<() => void>();

function commit(next: AppearanceSnapshot, persist: { theme?: boolean; accent?: boolean }): void {
  currentSnapshot = next;
  applyDom(currentSnapshot);
  try {
    if (persist.theme) {
      getAppearanceStorage().setItem(THEME_STORAGE_KEY, next.dark ? 'dark' : 'light');
    }
    if (persist.accent) {
      getAppearanceStorage().setItem(ACCENT_STORAGE_KEY, JSON.stringify(next.accent));
    }
  } catch {
    // ignore storage errors in private contexts
  }
  for (const listener of listeners) listener();
}

export function getAppearanceSnapshot(): AppearanceSnapshot {
  return currentSnapshot;
}

export function subscribeAppearance(listener: () => void): () => void {
  listeners.add(listener);
  const onStorage = (ev: StorageEvent) => {
    if (ev.key === THEME_STORAGE_KEY) {
      commit({ ...currentSnapshot, dark: ev.newValue === 'dark' }, {});
    } else if (ev.key === ACCENT_STORAGE_KEY) {
      let parsed: unknown = null;
      try {
        parsed = ev.newValue ? JSON.parse(ev.newValue) : null;
      } catch {
        parsed = null;
      }
      commit({ ...currentSnapshot, accent: normalizeAccentPreference(parsed) }, {});
    }
  };
  if (typeof window !== 'undefined') window.addEventListener('storage', onStorage);
  return () => {
    listeners.delete(listener);
    if (typeof window !== 'undefined') window.removeEventListener('storage', onStorage);
  };
}

export function setDarkPreference(dark: boolean): void {
  commit({ ...currentSnapshot, dark }, { theme: true });
}

export function toggleDarkPreference(): void {
  setDarkPreference(!currentSnapshot.dark);
}

export function setAccentPreference(pref: AccentPreference): void {
  commit({ ...currentSnapshot, accent: normalizeAccentPreference(pref) }, { accent: true });
}

export function useAppearance(): AppearanceSnapshot & {
  setDark: (dark: boolean) => void;
  toggleDark: () => void;
  setAccent: (pref: AccentPreference) => void;
} {
  const snap = useSyncExternalStore(subscribeAppearance, getAppearanceSnapshot, getAppearanceSnapshot);
  return {
    ...snap,
    setDark: setDarkPreference,
    toggleDark: toggleDarkPreference,
    setAccent: setAccentPreference,
  };
}
