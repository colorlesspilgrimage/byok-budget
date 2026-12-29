import { createContext, useContext, type ReactNode } from 'react';
import type { Budget } from '../types';
import type { IpcBridge } from './ipc';
import type { TabId } from './tabs';

/**
 * Ambient app-shell values shared with every screen. Screens keep accepting explicit
 * `ipc`/`budgetId`/`currencyCode` props (tests render them directly), and fall back to
 * this context when those props are omitted by `App`.
 */
export interface Workspace {
  ipc: IpcBridge;
  budgetId: string | null;
  currencyCode: string;
  activeBudget: Budget | null;
  navigate: (tab: TabId) => void;
}

const WorkspaceContext = createContext<Workspace | null>(null);

export function WorkspaceProvider({ value, children }: { value: Workspace; children: ReactNode }) {
  return <WorkspaceContext.Provider value={value}>{children}</WorkspaceContext.Provider>;
}

/** Returns the active workspace; throws outside `WorkspaceProvider`. */
export function useWorkspace(): Workspace {
  const ws = useContext(WorkspaceContext);
  if (!ws) {
    throw new Error('useWorkspace must be used within a WorkspaceProvider');
  }
  return ws;
}

/** Returns the active workspace or null when rendered standalone (e.g. in component tests). */
export function useOptionalWorkspace(): Workspace | null {
  return useContext(WorkspaceContext);
}

/** Resolves the IPC bridge from an explicit prop first, then workspace context. */
export function useResolvedIpc(ipcProp?: IpcBridge): IpcBridge {
  const ws = useOptionalWorkspace();
  const resolved = ipcProp ?? ws?.ipc;
  if (!resolved) {
    throw new Error('An IpcBridge is required: pass an ipc prop or wrap the tree in a WorkspaceProvider.');
  }
  return resolved;
}

/** Returns the explicit ipc prop when present, otherwise the workspace bridge. */
export function useIpc(ipcProp?: IpcBridge): IpcBridge | null {
  const ws = useOptionalWorkspace();
  return ipcProp ?? ws?.ipc ?? null;
}
