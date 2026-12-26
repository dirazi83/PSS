// Types mirror the Rust structures in crates/core.
import { invoke } from './platform'

export type EngineKind = 'library' | 'fpkg_cli'

export const ENGINE_NAMES: Record<EngineKind, string> = {
  library: 'LibProsperoPkg helper',
  fpkg_cli: 'PSVIETHOA fpkg-cli (built-in engine)',
}

export interface Settings {
  work_in_game_folder: boolean
  library_dir: string
  parallel_jobs: number
  new_backup_each_backport: boolean
  engine_path: string
  packaging_engine: EngineKind
  fpkg_cli_path: string
  scan_depth: number
}

export interface ModuleInfo {
  path: string
  kind: 'elf' | 'fake_self' | 'protected_self' | 'other'
  sdk_major: number | null
  size: number
  note: string | null
}

export interface GameInfo {
  path: string
  title: string
  title_id: string | null
  content_id: string | null
  version: string | null
  sdk_major: number | null
  param_sdk: string | null
  required_firmware: string | null
  has_eboot: boolean
  has_param_json: boolean
  has_param_sfo: boolean
  has_icon: boolean
  size: number
  /** False after a quick scan: size, file count and the module list are incomplete. */
  measured: boolean
  file_count: number
  executables: ModuleInfo[]
  warnings: string[]
}

export interface GameStatus {
  backup: 'verified' | 'interrupted' | 'unverified' | 'none'
  backport: 'backported' | 'partial' | 'none'
  target_sdk: number | null
  package: 'verified' | 'none'
  needs_recovery: boolean
}

export interface Game {
  id: number
  key: string
  added_at: string
  scanned_at: string
  info: GameInfo
  status: GameStatus
}

export interface BackupSummary {
  backup_id: string
  created_at: string
  source_path: string
  game_version: string | null
  files: number
  total_bytes: number
  verified: boolean
  error: string | null
}

export interface Operation {
  id: string
  operation: string
  backup_id: string
  started_at: string
  finished_at: string | null
  status: 'pending' | 'completed' | 'partial' | 'failed' | 'recovered'
  target_sdk: number | null
  files_modified: { path: string; original_sha256: string | null; modified_sha256: string | null }[]
  error: string | null
}

export interface Snapshot {
  id: string
  created_at: string
  label: string
  backup_id: string
  backport: { target_sdk: number; partial: boolean } | null
  files: { path: string }[]
  removed: string[]
}

export interface BackportReport {
  operation_id: string
  target_sdk: number
  status: string
  created_at: string
  folder: string
  items: { path: string; action: string; old_sdk: number | null; new_sdk: number | null; note: string | null }[]
  param_json: string[]
  fakelib_files: string[]
}

export interface Package {
  id: number
  game_id: number
  key: string
  path: string
  size: number
  sha256: string
  built_at: string
  report: Record<string, unknown>
  console_status: 'not_tested' | 'works' | 'fails'
  console_note: string
  exists: boolean
}

export interface WorkspaceView {
  game: Omit<Game, 'status'>
  status: GameStatus
  root: string
  backups: BackupSummary[]
  partials: { name: string; source_path: string | null; started_at: string | null }[]
  working: null | {
    backup_id: string
    created_at: string
    operations: Operation[]
    backport: { target_sdk: number; partial: boolean } | null
    unresolved: Operation | null
    source_matches: boolean
    path: string
  }
  working_error: string | null
  snapshots: Snapshot[]
  reports: BackportReport[]
  packages: Package[]
}

export interface Change {
  path: string
  status: 'modified' | 'added' | 'removed'
  original_size: number | null
  current_size: number | null
  original_sha256: string | null
  current_sha256: string | null
  modified_at: string | null
  operation_id: string | null
  operation: string | null
  unexpected: boolean
}

export interface Compare {
  path: string
  original_size: number | null
  current_size: number | null
  differing_bytes: number
  first_difference: number | null
  original_hex: string
  current_hex: string
}

export interface Plan {
  target_sdk: number
  original_sdk: number | null
  items: { path: string; kind: string; action: 'patch' | 'replace_and_patch' | 'skip' | 'blocked'; sdk_major: number | null; note: string | null }[]
  patchable: number
  blocked: number
  param_json: string[]
  errors: string[]
}

export type Restore = { mode: 'all' } | { mode: 'files'; paths: string[] } | { mode: 'snapshot'; snapshot_id: string }

export interface Preview {
  backup_id: string
  replace: string[]
  recreate: string[]
  remove: string[]
  unexpected: string[]
}

export interface BuildOptions {
  source: 'working' | 'original' | 'dump'
  output_dir: string | null
  file_name: string | null
  passcode: string
  overwrite: boolean
  /** The engine chosen in Settings when absent. */
  engine?: EngineKind | null
}

export interface Preflight {
  title: string
  title_id: string
  content_id: string
  version: string
  source: string
  sdk_major: number | null
  target_sdk: number | null
  engine: string | null
  engine_kind: EngineKind | null
  output_path: string
  output_exists: boolean
  size: number
  problems: string[]
  warnings: string[]
}

export type Spec =
  | { kind: 'backup' }
  | { kind: 'verify_backup'; backup_id: string }
  | { kind: 'discard_partial'; name: string }
  | { kind: 'create_working'; backup_id: string | null }
  | { kind: 'reset_working'; backup_id: string }
  | { kind: 'backport'; options: { target_sdk: number; fakelib: string | null; fake_sign: boolean; allow_blocked: boolean } }
  | { kind: 'backport_and_build'; target_sdk: number }
  | { kind: 'overlay'; folder: string }
  | { kind: 'snapshot'; label: string }
  | { kind: 'restore'; restore: Restore }
  | { kind: 'recover' }
  | { kind: 'export_original'; backup_id: string; destination: string }
  | { kind: 'build'; options: BuildOptions }
  | { kind: 'verify_package'; package_id: number; passcode: string }
  | { kind: 'cleanup' }

export interface CleanupPlan {
  game_folder: string
  work_folder: string
  files: number
  bytes: number
  keep: string[]
  problems: string[]
}

export interface Job {
  id: number
  game_id: number
  key: string
  kind: string
  status: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled' | 'interrupted'
  created_at: string
  started_at: string | null
  finished_at: string | null
  error: string | null
}

export interface LogEntry {
  timestamp: string
  title_id: string
  operation_id: string
  operation_type: string
  source: string
  destination: string
  status: string
  message: string
}

export interface EngineStatus {
  available: boolean
  kind?: EngineKind
  path?: string
  error?: string
  info?: { engine: string; version: string | null; commit?: string; sha3?: string; runtime?: string }
}

export interface Dashboard {
  games: number
  backed_up: number
  backported: number
  ready: number
  packages: number
  failed: number
  needs_recovery: number
  interrupted_jobs: number
  recent: Job[]
}

export const api = {
  getSettings: () => invoke<Settings>('get_settings'),
  saveSettings: (settings: Settings) => invoke<void>('save_settings', { settings }),
  /** Without a kind: the engine chosen in Settings. */
  engineStatus: (kind?: EngineKind) => invoke<EngineStatus>('engine_status', { kind: kind ?? null }),
  addFolders: (paths: string[]) => invoke<{ added: number[]; errors: string[] }>('add_folders', { paths }),
  library: () => invoke<Game[]>('library'),
  rescan: (gameId: number) => invoke<void>('rescan', { gameId }),
  removeGame: (gameId: number) => invoke<void>('remove_game', { gameId }),
  gameIcon: (gameId: number) => invoke<string | null>('game_icon', { gameId }),
  workspace: (gameId: number) => invoke<WorkspaceView>('workspace_view', { gameId }),
  changes: (gameId: number, full: boolean) => invoke<Change[]>('changes', { gameId, full }),
  compare: (gameId: number, path: string) => invoke<Compare>('compare_file', { gameId, path }),
  backportPlan: (gameId: number, targetSdk: number) => invoke<{ from: string; plan: Plan }>('backport_plan', { gameId, targetSdk }),
  restorePreview: (gameId: number, restore: Restore) => invoke<Preview>('restore_preview', { gameId, restore }),
  preflight: (gameId: number, options: BuildOptions) => invoke<Preflight>('package_preflight', { gameId, options }),
  cleanupPreview: (gameId: number) => invoke<CleanupPlan>('cleanup_preview', { gameId }),
  enqueue: (gameIds: number[], spec: Spec) => invoke<number[]>('enqueue', { gameIds, spec }),
  jobs: () => invoke<{ paused: boolean; jobs: Job[] }>('jobs'),
  cancelJob: (jobId: number) => invoke<void>('cancel_job', { jobId }),
  cancelAllJobs: () => invoke<number>('cancel_all_jobs'),
  resetSettings: () => invoke<void>('reset_settings'),
  retryJob: (jobId: number) => invoke<number>('retry_job', { jobId }),
  setPaused: (paused: boolean) => invoke<void>('set_paused', { paused }),
  clearHistory: () => invoke<void>('clear_history'),
  dashboard: () => invoke<Dashboard>('dashboard'),
  logs: (titleId: string, operation: string, search: string, errorsOnly: boolean) =>
    invoke<LogEntry[]>('logs', { titleId, operation, search, errorsOnly }),
  packages: () => invoke<Package[]>('packages'),
  setConsoleResult: (packageId: number, status: string, note: string) =>
    invoke<void>('set_console_result', { packageId, status, note }),
  inspectPackage: (packageId: number) => invoke<unknown>('inspect_package', { packageId }),
  exportReport: (packageId: number, destination: string) => invoke<void>('export_report', { packageId, destination }),
  exportDiagnostics: (destination: string) => invoke<void>('export_diagnostics', { destination }),
  about: () => invoke<{ version: string; os: string; arch: string; data_dir: string; engine_limitation: string }>('about'),
}
