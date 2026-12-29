// Calls into crates/studio. Types mirror its Rust structures.
import { invoke } from './platform'

export interface Pkg {
  path: string
  console: 'PS4' | 'PS5'
  title: string
  title_id: string
  content_id: string
  category: string
  version: string
  app_ver: string
  ver: string
  app_type: string
  format: string
  parental_level: string
  sys_ver: string
  region: string
  languages: string
  size: number
}

export interface Planned {
  path: string
  old_name: string
  new_name: string
  status: 'unchanged' | 'rename' | 'conflict'
}

export type InstallMethod = 'ps4_rpi' | 'ps5_dpi_v2' | 'ps5_dpi_v1'

export interface Install {
  path: string
  /** `sent`: the console has it, but the result is unknown. */
  state: 'working' | 'done' | 'sent' | 'failed'
  percent: number
  message: string
}

export interface Console {
  ip: string
  /** A guess unless `announced`. */
  kind: 'PS4' | 'PS5' | ''
  name: string
  announced: boolean
  /** Homebrew ports found open. */
  ports: number[]
}

const call = <T>(command: string, args: Record<string, unknown> = {}) => invoke<T>('studio', { command, args })

export const studio = {
  config: (section: string) => call<Record<string, unknown>>('config_get', { section }),
  saveConfig: (section: string, values: Record<string, unknown>) => call<null>('config_set', { section, values }),
  /** Starting a scan stops any other scan. */
  scan: (id: number, paths: string[]) => call<{ packages: Pkg[]; skipped: string[]; cancelled: boolean }>('pkg_scan', { id, paths }),
  cancelScan: () => call<null>('pkg_scan_cancel'),
  cover: (path: string) => call<string | null>('pkg_cover', { path }),
  planRename: (packages: Pkg[], template: string, dashes: boolean) => call<Planned[]>('rename_plan', { packages, template, dashes }),
  applyRename: (items: { path: string; new_name: string }[]) =>
    call<{ path: string; new_path: string | null; error: string | null }[]>('rename_apply', { items }),
  detectConsoles: () => call<Console[]>('console_detect'),
  checkConsole: (method: InstallMethod, ip: string) => call<null>('install_check', { method, ip }),
  /** One at a time; resolves when all are dealt with. Progress arrives as `pkg-install` events. */
  install: (method: InstallMethod, ip: string, paths: string[]) => call<Install[]>('install', { method, ip, paths }),
  stopInstall: () => call<null>('install_stop'),
  exportCsv: (destination: string, rows: string[][]) => call<null>('csv_export', { destination, rows }),
}
