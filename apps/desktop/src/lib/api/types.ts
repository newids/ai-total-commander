// Wire contract shared with the Rust core (crates/core/src/types.rs). Keep both in sync.

export interface Entry {
  name: string;
  path: string;
  isDir: boolean;
  /** Symlink or Windows junction. Never followed by operations. */
  isSymlink: boolean;
  hidden: boolean;
  size: number;
  modifiedMs: number | null;
}

export interface Listing {
  path: string;
  parent: string | null;
  entries: Entry[];
}

export interface Root {
  path: string;
  label: string;
}

/** copy/move/rename: target is the FULL destination path, not the containing folder. */
export type OpKind = 'mkdir' | 'copy' | 'move' | 'rename' | 'trash';

export interface Operation {
  id: string;
  kind: OpKind;
  source: string | null;
  target: string | null;
  reason: string | null;
  /** Set by the GPUI app only. mtimeNs does not fit into a number without loss. */
  sourceStat?: { size: number; mtimeNs: number | null } | null;
}

export type Origin = 'user' | 'ai' | 'mcp';

export interface Plan {
  id: string;
  origin: Origin;
  command: string | null;
  scopeRoots: string[];
  operations: Operation[];
  resumes?: string | null;
}

export type Risk = 'low' | 'medium' | 'high';

export interface Issue {
  opId: string | null;
  code: string;
  message: string;
}

export interface PlanReport {
  risk: Risk;
  /** Any violation means the plan must not run. */
  violations: Issue[];
  /** Operations with a conflict are skipped at execution. */
  conflicts: Issue[];
  counts: { mkdir: number; copy: number; move: number; rename: number; trash: number };
}

export type OpStatus = 'done' | 'skipped' | 'failed';

export interface OpResult {
  opId: string;
  status: OpStatus;
  message: string | null;
}

export interface BatchResult {
  batchId: string;
  results: OpResult[];
  undoable: boolean;
}

export interface BatchSummary {
  batchId: string;
  timestampMs: number;
  origin: Origin;
  command: string | null;
  opCount: number;
  doneCount: number;
  failedCount: number;
  undoable: boolean;
  undoableCount?: number;
  undone: boolean;
}

export interface Progress {
  batchId: string;
  done: number;
  total: number;
  current: string | null;
}

export interface TextPreview {
  text: string;
  truncated: boolean;
  /** true when the file does not look like text; text is then empty. */
  binary: boolean;
  size: number;
}

/** Everything the UI needs from the backend. Implemented by tauri.ts and mock.ts. */
export interface Backend {
  homeDir(): Promise<string>;
  roots(): Promise<Root[]>;
  listDir(path: string): Promise<Listing>;
  validatePlan(plan: Plan): Promise<PlanReport>;
  /** onProgress is called while the batch runs. */
  executePlan(plan: Plan, onProgress?: (p: Progress) => void): Promise<BatchResult>;
  history(limit: number): Promise<BatchSummary[]>;
  undo(batchId: string): Promise<BatchResult>;
  readTextPreview(path: string, maxBytes: number): Promise<TextPreview>;
  /** Open with the OS default application. */
  openPath(path: string): Promise<void>;
}
