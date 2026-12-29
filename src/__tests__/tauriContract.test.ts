import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = process.cwd();
const read = (...parts: string[]) => readFileSync(join(root, ...parts), 'utf8');

function splitTopLevel(input: string, sep: string): string[] {
  return input.split(sep).map((s) => s.trim());
}

describe('Tauri IPC contract', () => {
  it('every invoke() command is registered in generate_handler!', () => {
    const libRs = read('src-tauri', 'src', 'lib.rs');
    const startMarker = 'tauri::generate_handler![';
    const start = libRs.indexOf(startMarker);
    expect(start, 'generate_handler! macro must exist in lib.rs').toBeGreaterThanOrEqual(0);
    const end = libRs.indexOf('])', start);
    expect(end, 'generate_handler! macro must be closed').toBeGreaterThan(start);
    expect(libRs.slice(Math.max(0, start - 60), start)).toContain('.invoke_handler(');

    const handlers = splitTopLevel(libRs.slice(start + startMarker.length, end), ',')
      .filter((entry) => entry.length > 0 && !entry.startsWith('//'))
      .map((entry) => entry.split('::').pop()!.trim());
    expect(handlers.length).toBeGreaterThan(120);
    expect(new Set(handlers).size).toBe(handlers.length);
    const handlerSet = new Set(handlers);

    const ipcTs = read('src', 'lib', 'ipc.ts');
    const ipcCommands = Array.from(
      ipcTs.matchAll(/invoke[^(']*\(\s*['"]([a-z0-9_]+)['"]/g),
      (m) => m[1],
    );
    expect(ipcCommands.length).toBeGreaterThan(120);

    const unknown = [...new Set(ipcCommands)].filter((cmd) => !handlerSet.has(cmd));
    expect(unknown, `IPC commands missing from Rust generate_handler!: ${unknown.join(', ')}`).toEqual([]);

    // No invoke() calls live outside src/lib/ipc.ts (single bridge boundary).
    const otherInvokeFiles: string[] = [];
    const walk = (dir: string) => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) {
          if (entry.name !== '__tests__' && entry.name !== 'node_modules') walk(full);
        } else if (/\.(ts|tsx)$/.test(entry.name) && !full.endsWith(join('src', 'lib', 'ipc.ts'))) {
          const src = readFileSync(full, 'utf8');
          if (/\binvoke\s*[<(]/.test(src)) otherInvokeFiles.push(full);
        }
      }
    };
    walk(join(root, 'src'));
    expect(otherInvokeFiles, `invoke() used outside src/lib/ipc.ts: ${otherInvokeFiles.join(', ')}`).toEqual([]);
  });

  it('IpcBridge methods are implemented by both TauriIpc and MockIpc', () => {
    const ipcTs = read('src', 'lib', 'ipc.ts');
    const ifaceStart = ipcTs.indexOf('export interface IpcBridge {');
    expect(ifaceStart).toBeGreaterThanOrEqual(0);
    const ifaceEnd = ipcTs.indexOf('\n}', ifaceStart);
    const ifaceBody = ipcTs.slice(ifaceStart, ifaceEnd);
    const methods = Array.from(ifaceBody.matchAll(/^\s{2}([a-zA-Z0-9_]+)\s*\(/gm), (m) => m[1]);
    expect(methods.length).toBeGreaterThan(120);

    const diff = (src: string, marker: string) => {
      const idx = src.indexOf(marker);
      expect(idx, `${marker} must exist`).toBeGreaterThanOrEqual(0);
      return new Set(
        Array.from(src.slice(idx).matchAll(/^\s{2}(?:async\s+)?([a-zA-Z0-9_]+)\s*\(/gm), (m) => m[1]),
      );
    };
    const tauriMethods = diff(ipcTs, 'export class TauriIpc implements IpcBridge {');
    const mockTs = read('src', 'lib', 'mockIpc.ts');
    const mockMethods = diff(mockTs, 'export class MockIpc implements IpcBridge');

    const missingFromTauri = methods.filter((m) => !tauriMethods.has(m));
    const missingFromMock = methods.filter((m) => !mockMethods.has(m));
    expect(missingFromTauri, `IpcBridge methods missing on TauriIpc: ${missingFromTauri.join(', ')}`).toEqual([]);
    expect(missingFromMock, `IpcBridge methods missing on MockIpc: ${missingFromMock.join(', ')}`).toEqual([]);
  });
});

describe('Tauri CSP contract', () => {
  it('keeps a strict script-src and local-only connect-src', () => {
    const conf = JSON.parse(read('src-tauri', 'tauri.conf.json'));
    expect(conf.app.withGlobalTauri).toBe(false);

    const csp: string = conf.app.security.csp;
    expect(typeof csp).toBe('string');
    const directives = new Map<string, string[]>();
    for (const part of csp.split(';').map((s) => s.trim()).filter(Boolean)) {
      const [name, ...tokens] = part.split(/\s+/);
      directives.set(name, tokens);
    }

    const scriptSrc = directives.get('script-src');
    expect(scriptSrc, 'script-src directive must be present').toBeDefined();
    expect(scriptSrc).toEqual(["'self'"]);
    for (const forbidden of ["'unsafe-inline'", "'unsafe-eval'", 'http:', 'https:', '*']) {
      expect(scriptSrc).not.toContain(forbidden);
    }
    expect(scriptSrc!.every((tok) => tok === "'self'")).toBe(true);

    const connectSrc = directives.get('connect-src');
    expect(connectSrc, 'connect-src directive must be present').toBeDefined();
    const allowedConnect = new Set(["'self'", 'ipc:', 'http://ipc.localhost']);
    expect(connectSrc!.every((tok) => allowedConnect.has(tok))).toBe(true);
    expect(new Set(connectSrc!)).toEqual(allowedConnect);
  });
});

describe('Tauri capabilities contract', () => {
  it('keeps the default capability minimal and main-window only', () => {
    const cap = JSON.parse(read('src-tauri', 'capabilities', 'default.json'));
    expect(cap.windows).toEqual(['main']);
    const minimalAllowlist = ['core:default', 'core:event:default', 'dialog:allow-open', 'dialog:allow-save'];
    expect(cap.permissions).toEqual(minimalAllowlist);
    for (const perm of cap.permissions as string[]) {
      expect(minimalAllowlist).toContain(perm);
      expect(perm).not.toMatch(/^(core:window|shell|http)/);
    }
  });
});
