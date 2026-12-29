import { beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import cssSource from '../index.css?raw';
import themeInitSource from '../../public/theme-init.js?raw';
import {
  ACCENT_PRESETS,
  ACCENT_SHADES,
  customAccentScale,
  getAppearanceStorage,
  isValidHexColor,
  normalizeAccentPreference,
} from '../lib/appearance';
import { MockIpc } from '../lib/mockIpc';
import { App as StaticApp } from '../App';
import { activateMockAi } from './testUtils';

async function loadAppearanceFresh() {
  vi.resetModules();
  return import('../lib/appearance');
}

describe('appearance engine & tokens', () => {
  beforeEach(() => {
    getAppearanceStorage().clear();
    document.documentElement.className = '';
    document.documentElement.removeAttribute('style');
  });

  it('defines default teal CSS variables and dark/light color-scheme in index.css', () => {
    expect(cssSource).toContain('@theme inline');
    expect(cssSource).toContain('--color-accent-600: var(--accent-600)');
    expect(cssSource).toContain('--accent-600: #0d9488');
    expect(cssSource).toContain('color-scheme: dark');
  });

  it('builds a full 50–950 hex scale for custom hex colors preserving hue', () => {
    const scale = customAccentScale('#e11d48');
    for (const shade of ACCENT_SHADES) {
      expect(isValidHexColor(scale[shade])).toBe(true);
    }
    // 50 tint is very light, 950 is dark
    expect(scale[50]).not.toBe(scale[950]);
    expect(customAccentScale('not-a-color')[600]).toBe('#0d9488');
  });

  it('normalizes malformed stored preferences safely', () => {
    expect(normalizeAccentPreference(null)).toEqual({ presetId: 'teal' });
    expect(normalizeAccentPreference({ presetId: 'neon' })).toEqual({ presetId: 'teal' });
    expect(normalizeAccentPreference({ presetId: 'custom', customHex: 'bad' })).toEqual({
      presetId: 'teal',
    });
    expect(normalizeAccentPreference({ presetId: 'custom', customHex: '#AABBCC' })).toEqual({
      presetId: 'custom',
      customHex: '#aabbcc',
    });
  });

  it('persists accent preference and CSS variables across fresh module loads', async () => {
    const first = await loadAppearanceFresh();
    first.setAccentPreference({ presetId: 'indigo' });
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe('#4f46e5');
    expect(document.documentElement.dataset.accent).toBe('indigo');

    const second = await loadAppearanceFresh();
    expect(second.getAppearanceSnapshot().accent).toEqual({ presetId: 'indigo' });
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe('#4f46e5');
  });

  it('includes reduced-motion handling for all premium animation classes', () => {
    expect(cssSource).toContain('prefers-reduced-motion: reduce');
    for (const cls of [
      'animate-page-in',
      'animate-backdrop-in',
      'animate-modal-in',
      'animate-palette-in',
      'animate-toast-in',
      'animate-nav-pill',
    ]) {
      expect(cssSource).toContain(`.${cls}`);
    }
  });


  it('pre-hydration /theme-init.js applies dark class and matching accent scales synchronously', () => {
    const runBootstrap = (store: Record<string, string>) => {
      document.documentElement.className = '';
      document.documentElement.removeAttribute('style');
      delete document.documentElement.dataset.accent;
      const storage = {
        getItem: (k: string) => (k in store ? store[k] : null),
      };
      new Function('document', 'localStorage', themeInitSource)({ documentElement: document.documentElement }, storage);
    };

    runBootstrap({ 'byok-theme': 'dark', 'byok-accent': JSON.stringify({ presetId: 'indigo' }) });
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(document.documentElement.style.colorScheme).toBe('dark');
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe('#4f46e5');

    runBootstrap({ 'byok-accent': JSON.stringify({ presetId: 'custom', customHex: '#e11d48' }) });
    expect(document.documentElement.classList.contains('dark')).toBe(false);
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe(customAccentScale('#e11d48')[600]);

    // Malformed storage never throws and leaves defaults intact
    runBootstrap({ 'byok-accent': '{not-json' });
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe('#0d9488');
  });

  it('ships 10 distinct accent presets', () => {
    expect(ACCENT_PRESETS.length).toBe(10);
    expect(new Set(ACCENT_PRESETS.map((p) => p.scale[600])).size).toBe(10);
  });
});

describe('AppearanceCard integration with App', () => {
  // Fresh module instances per test so lazily imported pages share the same
  // workspace context module as the App tree.
  let App: typeof StaticApp = StaticApp;

  beforeEach(async () => {
    cleanup();
    getAppearanceStorage().clear();
    vi.resetModules();
    const appearance = await import('../lib/appearance');
    appearance.setDarkPreference(false);
    appearance.setAccentPreference({ presetId: 'teal' });
    App = (await import('../App')).App;
  });

  async function openSettings(user: ReturnType<typeof userEvent.setup>) {
    await screen.findByLabelText('Active budget');
    await user.click(screen.getByRole('button', { name: 'Settings' }));
    await screen.findByText('Appearance');
  }

  it('switches presets, custom hex, and resets from Settings Appearance card', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);
    await openSettings(user);

    const indigo = screen.getByRole('button', { name: 'Accent color Indigo' });
    await user.click(indigo);
    expect(indigo.getAttribute('aria-pressed')).toBe('true');
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe('#4f46e5');
    expect(JSON.parse(getAppearanceStorage().getItem('byok-accent') || '{}')).toEqual({ presetId: 'indigo' });

    fireEvent.change(screen.getByLabelText('Custom accent color'), { target: { value: '#e11d48' } });
    expect(document.documentElement.dataset.accent).toBe('custom');
    expect(document.documentElement.style.getPropertyValue('--accent-600')).not.toBe('#4f46e5');
    expect(JSON.parse(getAppearanceStorage().getItem('byok-accent') || '{}').presetId).toBe('custom');

    await user.click(screen.getByRole('button', { name: 'Reset to Teal' }));
    expect(document.documentElement.style.getPropertyValue('--accent-600')).toBe('#0d9488');
  });

  it('keeps Settings theme controls and header dark-mode toggle in sync', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);
    await openSettings(user);

    const darkBtn = screen.getByRole('button', { name: 'Dark' });
    await user.click(darkBtn);
    expect(darkBtn.getAttribute('aria-pressed')).toBe('true');
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(getAppearanceStorage().getItem('byok-theme')).toBe('dark');

    const headerLight = screen.getByRole('button', { name: 'Switch to light theme' });
    await user.click(headerLight);
    expect(darkBtn.getAttribute('aria-pressed')).toBe('false');
    expect(document.documentElement.classList.contains('dark')).toBe(false);
    expect(getAppearanceStorage().getItem('byok-theme')).toBe('light');
  });

  it('wraps tab content in the page-enter transition container and animates dialogs', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    const { container } = render(<App ipc={ipc} />);
    await waitFor(() => expect(container.querySelector('.animate-page-in')).not.toBeNull());

    await user.click(screen.getByTestId('header-new-transaction'));
    await screen.findByRole('dialog');
    await waitFor(() => expect(document.querySelector('.animate-modal-in')).not.toBeNull());
    expect(document.querySelector('.animate-backdrop-in')).not.toBeNull();
  });
});
