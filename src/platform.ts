// Transport layer shared by the Tauri desktop shell and the self-hosted web
// build. Everything that differs between the two lives here: command calls,
// event subscription, and native dialogs (folder/file pickers, confirm, reveal).
import { invoke as tauriInvoke } from '@tauri-apps/api/core'
import { listen as tauriListen, type UnlistenFn } from '@tauri-apps/api/event'
import {
  ask as tauriAsk,
  open as tauriOpen,
  save as tauriSave,
  type ConfirmDialogOptions,
  type OpenDialogOptions,
  type SaveDialogOptions,
} from '@tauri-apps/plugin-dialog'
import { revealItemInDir as tauriReveal } from '@tauri-apps/plugin-opener'

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
/** The Mac window has no title bar of its own: the page leaves room for its buttons. */
export const isMac = isTauri && navigator.userAgent.includes('Mac')

export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauri) return tauriInvoke<T>(command, args)
  const res = await fetch('/api/invoke', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ command, args: args ?? {} }),
  })
  const text = await res.text()
  const data = text ? JSON.parse(text) : null
  if (!res.ok) throw new Error((data as { error?: string } | null)?.error ?? `HTTP ${res.status}`)
  return data as T
}

let events: EventSource | undefined

export async function listen<T>(
  event: string,
  handler: (e: { payload: T }) => void,
): Promise<UnlistenFn> {
  if (isTauri) return tauriListen<T>(event, handler)
  // One for the whole page: browsers allow six connections to a server, and these stay open.
  const source = (events ??= new EventSource('/api/events'))
  const onEvent = (msg: Event) => {
    const raw = (msg as MessageEvent).data as string
    handler({ payload: raw ? JSON.parse(raw) : null })
  }
  source.addEventListener(event, onEvent)
  return () => source.removeEventListener(event, onEvent)
}

// In the browser there is no native dialog; the server's filesystem is not the
// browser's, so the user types (or pastes) the path on the host running PS5PKG.
export async function open(options: OpenDialogOptions): Promise<string | string[] | null> {
  if (isTauri) return tauriOpen(options)
  const multiple = options?.multiple ?? false
  const what = options?.directory ? 'folder' : 'file'
  const title = options?.title ?? `Enter ${what} path (on the server)`
  const value = window.prompt(title)?.trim()
  if (!value) return null
  return multiple ? value.split(',').map((s) => s.trim()).filter(Boolean) : value
}

export async function save(options: SaveDialogOptions): Promise<string | null> {
  if (isTauri) return tauriSave(options)
  const title = options?.title ?? 'Enter destination path (on the server)'
  const value = window.prompt(title, options?.defaultPath ?? '')?.trim()
  return value || null
}

export async function ask(message: string, options?: ConfirmDialogOptions): Promise<boolean> {
  if (isTauri) return tauriAsk(message, options)
  return window.confirm(message)
}

export async function revealItemInDir(path: string): Promise<void> {
  if (isTauri) return tauriReveal(path)
  void path // Nothing to reveal in a browser; the path is already shown in the UI.
}
