import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { CUSTOM_IPC_METHODS, TAURI_COMMAND_ROUTES } from '../lib/ipc';
import { MockIpc } from '../lib/mockIpc';

const root = process.cwd();
const read = (...parts: string[]) => readFileSync(join(root, ...parts), 'utf8');

function splitTopLevel(input: string, sep: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let current = '';
  for (const ch of input) {
    if ('<([{'.includes(ch)) depth += 1;
    else if ('>)]}'.includes(ch)) depth -= 1;
    if (ch === sep && depth === 0) {
      parts.push(current.trim());
      current = '';
    } else {
      current += ch;
    }
  }
  if (current.trim().length > 0) parts.push(current.trim());
  return parts;
}

function findMatchingParen(src: string, openIdx: number): number {
  let depth = 0;
  for (let i = openIdx; i < src.length; i += 1) {
    if (src[i] === '(') depth += 1;
    else if (src[i] === ')') {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

type RustParam = { name: string; type: string };

function parseRustParams(signature: string): RustParam[] {
  const params: RustParam[] = [];
  for (const raw of splitTopLevel(signature, ',')) {
    const stripped = raw.replace(/^#\[[^\]]*\]\s*/, '');
    const colon = stripped.indexOf(':');
    if (colon < 0) continue;
    let name = stripped.slice(0, colon).trim();
    if (name.startsWith('mut ')) name = name.slice(4).trim();
    const type = stripped
      .slice(colon + 1)
      .replace(/\s+/g, ' ')
      .trim();
    params.push({ name, type });
  }
  return params;
}

function rustCommandParams(files: Map<string, string>, cmd: string): RustParam[] | null {
  const escaped = cmd.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const patterns = [
    new RegExp(`\\bpub\\s+(?:async\\s+)?fn\\s+${escaped}\\s*\\(`),
    new RegExp(`\\bpub\\s+async\\s+fn\\s+${escaped}_inner\\s*\\(`),
  ];
  for (const pattern of patterns) {
    for (const src of files.values()) {
      const match = pattern.exec(src);
      if (!match) continue;
      const open = match.index + match[0].length - 1;
      const close = findMatchingParen(src, open);
      if (close < 0) continue;
      return parseRustParams(src.slice(open + 1, close));
    }
  }
  return null;
}

/** Tauri injects these parameters by type; they are not part of the invoke payload. */
function isInjectedParam(param: RustParam): boolean {
  return (
    param.type.includes('State<') ||
    param.type === '&AppState' ||
    param.type.endsWith('AppHandle')
  );
}

function snakeToCamel(name: string): string {
  return name.replace(/_([a-z0-9])/g, (_, ch: string) => ch.toUpperCase());
}

function parseGenerateHandlerNames(libRs: string): string[] {
  const startMarker = 'tauri::generate_handler![';
  const start = libRs.indexOf(startMarker);
  expect(start, 'generate_handler! macro must exist in lib.rs').toBeGreaterThanOrEqual(0);
  const end = libRs.indexOf('])', start);
  expect(end, 'generate_handler! macro must be closed').toBeGreaterThan(start);
  expect(libRs.slice(Math.max(0, start - 60), start)).toContain('.invoke_handler(');

  const entries = libRs
    .slice(start + startMarker.length, end)
    .split(',')
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0 && !entry.startsWith('//'));
  return entries.map((entry) => entry.split('::').pop()!.trim());
}

describe('Tauri IPC contract', () => {
  it('every ROUTES command is registered in generate_handler!', () => {
    const libRs = read('src-tauri', 'src', 'lib.rs');
    const handlers = parseGenerateHandlerNames(libRs);
    expect(handlers.length).toBeGreaterThan(120);
    expect(new Set(handlers).size).toBe(handlers.length);
    const handlerSet = new Set(handlers);

    const routes = Object.entries(TAURI_COMMAND_ROUTES);
    expect(routes.length).toBeGreaterThan(120);
    const routeCommands = routes.map(([, route]) => route.cmd);
    expect(new Set(routeCommands).size).toBe(routeCommands.length);

    const unknownRoutes = routeCommands.filter((cmd) => !handlerSet.has(cmd));
    expect(
      unknownRoutes,
      `ROUTES commands missing from Rust generate_handler!: ${unknownRoutes.join(', ')}`,
    ).toEqual([]);

    // Custom bridge methods still call literal command names; they must be registered too.
    const ipcTs = read('src', 'lib', 'ipc.ts');
    const literalCommands = Array.from(
      ipcTs.matchAll(/invoke[^(']*\(\s*['"]([a-z0-9_]+)['"]/g),
      (m) => m[1],
    );
    const unknownLiteral = [...new Set(literalCommands)].filter((cmd) => !handlerSet.has(cmd));
    expect(
      unknownLiteral,
      `IPC commands missing from Rust generate_handler!: ${unknownLiteral.join(', ')}`,
    ).toEqual([]);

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
    expect(
      otherInvokeFiles,
      `invoke() used outside src/lib/ipc.ts: ${otherInvokeFiles.join(', ')}`,
    ).toEqual([]);
  });

  it('ROUTES and custom methods cover IpcBridge, and MockIpc implements it', () => {
    const ipcTs = read('src', 'lib', 'ipc.ts');
    const ifaceStart = ipcTs.indexOf('export interface IpcBridge {');
    expect(ifaceStart).toBeGreaterThanOrEqual(0);
    const ifaceEnd = ipcTs.indexOf('\n}', ifaceStart);
    const ifaceBody = ipcTs.slice(ifaceStart, ifaceEnd);
    const methods = Array.from(ifaceBody.matchAll(/^\s{2}([a-zA-Z0-9_]+)\s*\(/gm), (m) => m[1]);
    expect(methods.length).toBeGreaterThan(120);

    const routeKeys = Object.keys(TAURI_COMMAND_ROUTES);
    const customKeys: readonly string[] = CUSTOM_IPC_METHODS;
    expect(new Set(routeKeys).size).toBe(routeKeys.length);
    expect(new Set(customKeys).size).toBe(customKeys.length);

    const overlap = routeKeys.filter((key) => customKeys.includes(key));
    expect(overlap, `methods both routed and custom: ${overlap.join(', ')}`).toEqual([]);

    const covered = new Set([...routeKeys, ...customKeys]);
    const missingFromRoutes = methods.filter((method) => !covered.has(method));
    expect(
      missingFromRoutes,
      `IpcBridge methods missing from ROUTES/CUSTOM_IPC_METHODS: ${missingFromRoutes.join(', ')}`,
    ).toEqual([]);

    const methodSet = new Set(methods);
    const extraRoutes = routeKeys.filter((key) => !methodSet.has(key));
    expect(extraRoutes, `ROUTES keys not on IpcBridge: ${extraRoutes.join(', ')}`).toEqual([]);
    expect(routeKeys.length + customKeys.length).toBe(methods.length);

    const mockMethods = new Set(
      Object.getOwnPropertyNames(MockIpc.prototype).filter((name) => name !== 'constructor'),
    );
    const missingFromMock = methods.filter((method) => !mockMethods.has(method));
    expect(
      missingFromMock,
      `IpcBridge methods missing on MockIpc: ${missingFromMock.join(', ')}`,
    ).toEqual([]);

    // MockIpc must stay lazily loaded from getDefaultIpc (no static import in ipc.ts).
    expect(ipcTs).not.toMatch(/import[^;]*from\s+['"]\.\/mockIpc['"]/);
    expect(ipcTs).toMatch(/import\(\s*['"]\.\/mockIpc['"]\s*\)/);
  });

  it('ROUTES payload keys match Rust command parameter names', () => {
    const commandsDir = join(root, 'src-tauri', 'src', 'commands');
    const files = new Map<string, string>();
    for (const entry of readdirSync(commandsDir)) {
      if (entry.endsWith('.rs')) {
        files.set(`commands/${entry}`, readFileSync(join(commandsDir, entry), 'utf8'));
      }
    }
    files.set('notifications.rs', read('src-tauri', 'src', 'notifications.rs'));

    const failures: string[] = [];
    for (const [method, route] of Object.entries(TAURI_COMMAND_ROUTES)) {
      const params = rustCommandParams(files, route.cmd);
      if (!params) {
        failures.push(`${method}: no Rust command fn found for ${route.cmd}`);
        continue;
      }
      const expected = params
        .filter((param) => !isInjectedParam(param))
        .map((param) => snakeToCamel(param.name));
      const actual = [...route.args];
      if (
        expected.length !== actual.length ||
        expected.some((key, i) => key !== actual[i])
      ) {
        failures.push(
          `${method} -> ${route.cmd}: ROUTES args ${JSON.stringify(actual)} != Rust params ${JSON.stringify(expected)}`,
        );
      }
    }
    expect(failures, failures.join('\n')).toEqual([]);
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
