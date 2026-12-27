// PS5 Compressor commands (src-tauri/src/compressor.rs). Desktop only.
import { invoke } from './platform'

export interface GameDir {
  source_dir: string
  name: string
  title: string
}

export interface PackSettings {
  output_dir: string
  output_format: 'ffpfsc' | 'ffpfs' | 'exfat'
  compress: boolean
  compression_level: number
  skip_executable_compression: boolean
  auto_block_size: boolean
  shadowmount_compatible: boolean
  verify: boolean
  encrypted: boolean
  require_game_files: boolean
  cpu_count: number
  low_memory: boolean
  temp_path: string
}

export const defaultSettings = (): PackSettings => ({
  output_dir: '', output_format: 'ffpfsc', compress: true, compression_level: 9,
  skip_executable_compression: true, auto_block_size: true, shadowmount_compatible: false,
  verify: false, encrypted: false, require_game_files: false, cpu_count: 0, low_memory: false, temp_path: '',
})

export const compressor = {
  scan: (roots: string[], maxDepth = 3) => invoke<GameDir[]>('compress_scan', { roots, maxDepth }),
  pack: (index: number, source: string, output: string, settings: PackSettings, python: string, mkpfsRoot: string) =>
    invoke<string>('compress_pack', { index, source, output, settings, python: python || null, mkpfsRoot: mkpfsRoot || null }),
  unpack: (index: number, image: string, outDir: string, python: string, mkpfsRoot: string) =>
    invoke<string>('compress_unpack', { index, image, outDir, python: python || null, mkpfsRoot: mkpfsRoot || null }),
  cancel: () => invoke<void>('compress_cancel'),
}
