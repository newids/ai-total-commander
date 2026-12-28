import { Channel, invoke } from '@tauri-apps/api/core';
import type { Backend, Progress } from './types';

function channel(onProgress?: (p: Progress) => void): Channel<Progress> {
  const c = new Channel<Progress>();
  if (onProgress) c.onmessage = onProgress;
  return c;
}

export const tauri: Backend = {
  homeDir: () => invoke('home_dir'),
  roots: () => invoke('roots'),
  listDir: (path) => invoke('list_dir', { path }),
  validatePlan: (plan) => invoke('validate_plan', { plan }),
  executePlan: (plan, onProgress) => invoke('execute_plan', { plan, onProgress: channel(onProgress) }),
  history: (limit) => invoke('history', { limit }),
  // The Backend interface has no progress callback for undo, but the command requires a channel.
  undo: (batchId) => invoke('undo', { batchId, onProgress: channel() }),
  readTextPreview: (path, maxBytes) => invoke('read_text_preview', { path, maxBytes }),
  openPath: (path) => invoke('open_path', { path }),
};
