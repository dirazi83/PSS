// FTP client commands (src-tauri/src/ftp.rs). Desktop only.
import { invoke } from './platform'

export interface FtpOptions {
  host: string
  port: number
  user: string
  password: string
  anonymous: boolean
  passive: boolean
}

export interface Entry {
  name: string
  is_dir: boolean
  size: number
  modified: string
}

/** A saved connection, persisted in the config section `ftp_sites.sites`. */
export interface Site extends FtpOptions {
  id: string
  name: string
  remote_dir: string
}

export const ftp = {
  connect: (options: FtpOptions) => invoke<string>('ftp_connect', { options }),
  disconnect: () => invoke<void>('ftp_disconnect'),
  list: (path: string) => invoke<Entry[]>('ftp_list', { path }),
  mkdir: (path: string) => invoke<void>('ftp_mkdir', { path }),
  delete: (path: string, isDir: boolean) => invoke<void>('ftp_delete', { path, isDir }),
  rename: (src: string, dst: string) => invoke<void>('ftp_rename', { src, dst }),
  chmod: (mode: string, path: string) => invoke<string>('ftp_chmod', { mode, path }),
  raw: (command: string) => invoke<string>('ftp_raw', { command }),
  cancel: () => invoke<void>('ftp_cancel'),
  download: (remote: string, local: string) => invoke<void>('ftp_download', { remote, local }),
  upload: (local: string, remote: string) => invoke<void>('ftp_upload', { local, remote }),
}
