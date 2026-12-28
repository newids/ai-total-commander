import type { Backend } from './types';

// Dynamic import keeps the mock out of the bundle the desktop app loads.
export const isTauri = '__TAURI_INTERNALS__' in window;
export const backend: Backend = isTauri ? (await import('./tauri')).tauri : (await import('./mock')).createMock();
