import { Check, Moon, Palette, Sun } from 'lucide-react';
import { clsx } from 'clsx';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Button } from '../ui/button';
import { Badge } from '../ui/badge';
import {
  ACCENT_PRESETS,
  accentDisplayHex,
  useAppearance,
} from '../../lib/appearance';

export function AppearanceCard() {
  const { dark, accent, setDark, setAccent } = useAppearance();
  const isCustom = accent.presetId === 'custom';
  const previewColor =
    accent.presetId === 'custom' && accent.customHex
      ? accent.customHex
      : accentDisplayHex(accent);

  return (
    <Card>
      <CardHeader
        title="Appearance"
        description="Dark mode and accent color apply immediately across the app and are remembered on this device. Transitions respect your OS reduce-motion setting."
        action={<Palette className="h-4 w-4 text-slate-400" aria-hidden="true" />}
      />
      <CardContent className="space-y-6">
        <div className="space-y-2">
          <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
            Theme
          </div>
          <div className="flex flex-wrap gap-2" role="group" aria-label="Theme mode">
            <button
              type="button"
              aria-pressed={!dark}
              onClick={() => setDark(false)}
              className={clsx(
                'inline-flex cursor-pointer items-center gap-2 rounded-lg border px-3.5 py-2 text-sm font-medium transition-all duration-200',
                !dark
                  ? 'border-accent-600 bg-accent-50 text-accent-900 shadow-xs dark:bg-accent-950 dark:text-accent-100'
                  : 'border-slate-200 bg-white text-slate-700 hover:border-slate-300 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800',
              )}
            >
              <Sun className="h-4 w-4" aria-hidden="true" /> Light
            </button>
            <button
              type="button"
              aria-pressed={dark}
              onClick={() => setDark(true)}
              className={clsx(
                'inline-flex cursor-pointer items-center gap-2 rounded-lg border px-3.5 py-2 text-sm font-medium transition-all duration-200',
                dark
                  ? 'border-accent-500 bg-accent-950 text-accent-100 shadow-xs'
                  : 'border-slate-200 bg-white text-slate-700 hover:border-slate-300 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800',
              )}
            >
              <Moon className="h-4 w-4" aria-hidden="true" /> Dark
            </button>
          </div>
        </div>

        <div className="space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
              Accent color
            </div>
            <span className="font-mono text-xs text-slate-500 dark:text-slate-400">
              {isCustom ? `Custom ${previewColor}` : `Preset ${previewColor}`}
            </span>
          </div>
          <div className="grid grid-cols-3 gap-2 sm:grid-cols-5">
            {ACCENT_PRESETS.map((preset) => {
              const selected = !isCustom && accent.presetId === preset.id;
              return (
                <button
                  key={preset.id}
                  type="button"
                  aria-label={`Accent color ${preset.label}`}
                  aria-pressed={selected}
                  onClick={() => setAccent({ presetId: preset.id })}
                  className={clsx(
                    'group flex items-center gap-2 rounded-lg border px-2.5 py-2 text-xs font-medium transition-all duration-200 cursor-pointer',
                    selected
                      ? 'border-accent-500 bg-accent-50/70 text-slate-900 shadow-xs dark:bg-accent-950/50 dark:text-slate-100'
                      : 'border-slate-200 bg-white text-slate-700 hover:-translate-y-0.5 hover:border-slate-300 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800',
                  )}
                >
                  <span
                    className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full ring-2 ring-offset-1 ring-transparent transition-all duration-200 group-hover:scale-110"
                    style={{
                      backgroundColor: preset.scale[600],
                      boxShadow: selected ? `0 0 0 2px ${preset.scale[500]}` : undefined,
                    }}
                    aria-hidden="true"
                  >
                    {selected && <Check className="h-3 w-3 text-[var(--rail-ink)]" strokeWidth={3} />}
                  </span>
                  <span className="truncate">{preset.label}</span>
                </button>
              );
            })}
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-slate-200 bg-slate-50/70 px-3 py-2.5 dark:border-slate-700 dark:bg-slate-800/40">
            <label
              htmlFor="custom-accent-picker"
              className="flex cursor-pointer items-center gap-2.5 text-xs font-medium text-slate-700 dark:text-slate-200"
            >
              <input
                id="custom-accent-picker"
                type="color"
                aria-label="Custom accent color"
                value={previewColor}
                onChange={(e) => setAccent({ presetId: 'custom', customHex: e.target.value })}
                className="h-8 w-10 cursor-pointer rounded border border-slate-300 bg-transparent p-0.5 dark:border-slate-600"
              />
              Custom hex color
            </label>
            <div className="flex items-center gap-3">
              <code className="rounded bg-white px-1.5 py-0.5 text-xs text-slate-600 dark:bg-slate-900 dark:text-slate-300">
                {previewColor}
              </code>
              {isCustom && (
                <Button size="sm" variant="ghost" onClick={() => setAccent({ presetId: 'teal' })}>
                  Reset to Teal
                </Button>
              )}
            </div>
          </div>
        </div>

        <div className="space-y-2">
          <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
            Preview
          </div>
          <div className="flex flex-wrap items-center gap-3 rounded-lg border border-slate-200 p-3 transition-colors duration-200 dark:border-slate-700">
            <Button size="sm">Primary action</Button>
            <Button size="sm" variant="secondary">
              Secondary
            </Button>
            <Badge variant="accent">Accent badge</Badge>
            <span className="text-xs font-semibold text-accent-700 dark:text-accent-300">
              Accent link
            </span>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}
