// Shared components, hooks and formatting.
import { ask, listen, open, revealItemInDir } from './platform'
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { Badge as GlassBadge, Button as GlassButton, Card, type ButtonProps, type SemanticTone } from 'open-glass-ui'
import { Info, TriangleAlert } from 'lucide-react'
import { api, type Game, type Spec } from './api'
import { studio, type Pkg } from './studio'

export type Page =
  | 'pkg' | 'games' | 'queue' | 'exploit' | 'ftp' | 'compressor' | 'settings' | 'about'

export interface Shell {
  /** Increments whenever the queue changes, so views reload. */
  tick: number
  refresh: () => void
  games: Game[]
  go: (page: Page) => void
  notify: (message: string, tone?: 'good' | 'bad') => void
  progress: Record<number, { done: number; total: number; current: string }>
  /** Pages that handle files dropped on the window themselves. */
  drops: RefObject<Partial<Record<Page, (paths: string[]) => void>>>
}

export const ShellContext = createContext<Shell>(null as unknown as Shell)
export const useShell = () => useContext(ShellContext)

/** Loads data and reloads it when the dependencies or the queue change. */
export function useLoad<T>(load: () => Promise<T>, deps: unknown[]) {
  const { tick } = useShell()
  const [data, setData] = useState<T>()
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const key = JSON.stringify(deps)
  useEffect(() => setData(undefined), [key])
  useEffect(() => {
    let current = true
    setLoading(true)
    load()
      .then((value) => current && (setData(value), setError('')))
      .catch((reason) => current && setError(String(reason)))
      .finally(() => current && setLoading(false))
    return () => {
      current = false
    }
  }, [key, tick])
  return { data, error, loading }
}

/** Runs an action and shows any error. */
export function useAction() {
  const { notify, refresh } = useShell()
  return useCallback(
    async (action: () => Promise<unknown>, done?: string) => {
      try {
        await action()
        if (done) notify(done, 'good')
      } catch (reason) {
        notify(String(reason), 'bad')
      }
      refresh()
    },
    [notify, refresh],
  )
}

export function useQueue() {
  const act = useAction()
  return (gameIds: number[], spec: Spec) => act(() => api.enqueue(gameIds, spec), 'Added to the queue')
}

/** Sends files dropped on the window to this page instead of the Game Manager. */
export function useDrop(page: Page, handler: (paths: string[]) => void) {
  const { drops } = useShell()
  useEffect(() => {
    drops.current[page] = handler
  })
}

/** Reads .pkg files. Only the newest scan counts; starting one stops the last. */
export function useScan() {
  const { notify } = useShell()
  const [packages, setPackages] = useState<Pkg[]>([])
  const [scanning, setScanning] = useState(false)
  const [found, setFound] = useState(0)
  const latest = useRef(0)
  useEffect(() => {
    const stop = listen<{ id: number; found: number }>('pkg-scan', ({ payload }) => payload.id === latest.current && setFound(payload.found))
    return () => {
      stop.then((off) => off())
    }
  }, [])
  const scan = async (paths: string[]) => {
    const id = (latest.current = Date.now())
    setFound(0)
    setScanning(true)
    try {
      const result = await studio.scan(id, paths)
      if (id !== latest.current) return
      setPackages(result.packages)
      if (result.cancelled) notify(`Scan stopped: ${result.packages.length} package(s) read so far`)
      if (result.skipped.length) notify(`Could not read ${result.skipped.length} item(s): ${result.skipped.slice(0, 3).join(', ')}`, 'bad')
    } catch (error) {
      if (id === latest.current) notify(String(error), 'bad')
    } finally {
      if (id === latest.current) setScanning(false)
    }
  }
  return { packages, setPackages, scanning, found, scan, stop: () => void studio.cancelScan() }
}

/** One click: back up, backport to SDK 4 and build the package for one game. */
export function OneClickButton({ gameId, go }: { gameId: number; go?: () => void }) {
  const queue = useQueue()
  return (
    <Button
      tone="primary"
      title="Backs up the game, backports it to SDK 4 and builds a verified FPKG. The game files are not changed."
      onClick={async () => {
        await queue([gameId], { kind: 'backport_and_build', target_sdk: 4 })
        go?.()
      }}
    >
      Backup + Backport + Build
    </Button>
  )
}

/** Builds a package from the dump as it is, for consoles that need no backport. */
export function ConvertButton({ gameIds, go }: { gameIds: number[]; go?: () => void }) {
  const queue = useQueue()
  return (
    <Button
      title="Builds a verified FPKG straight from the game folder. No backup, no backport; the game files are only read."
      onClick={async () => {
        await queue(gameIds, { kind: 'build', options: { source: 'dump', output_dir: null, file_name: null, passcode: '', overwrite: false } })
        go?.()
      }}
    >
      Convert to PKG
    </Button>
  )
}

/** Irreversible, one game at a time: deletes the game dump and work files after showing exactly what goes. */
export function CleanupButton({ gameId, ready }: { gameId: number; ready: boolean }) {
  const { notify } = useShell()
  const queue = useQueue()
  const [busy, setBusy] = useState(false)
  const start = async () => {
    setBusy(true)
    try {
      const plan = await api.cleanupPreview(gameId)
      if (plan.problems.length) return notify(plan.problems.join(' · '), 'bad')
      const message = [
        `Permanently delete ${plan.files} files (${bytes(plan.bytes)}), including the original game dump and all backups?`,
        `Game folder:\n${plan.game_folder}`,
        ...(plan.work_folder.startsWith(plan.game_folder) ? [] : [`Work folder:\n${plan.work_folder}`]),
        `Kept:\n${plan.keep.join('\n')}`,
        'Only continue if you have already installed and tested the package. Its checksum is checked first. If it does not work, you will have to dump the game again. This cannot be undone.',
      ].join('\n\n')
      const agreed = await ask(message, { title: 'Delete everything but the package', kind: 'warning', okLabel: 'Delete permanently', cancelLabel: 'Cancel' })
      if (agreed) await queue([gameId], { kind: 'cleanup' })
    } catch (reason) {
      notify(String(reason), 'bad')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Button tone="danger" disabled={busy || !ready} title={ready ? undefined : 'Available once a verified package has been built'} onClick={start}>
      {busy ? 'Checking…' : 'Delete all but PKG…'}
    </Button>
  )
}

export const confirmAction = (message: string, title: string) => ask(message, { title, kind: 'warning' })
export const pickFolder = async (title: string) => (await open({ directory: true, title })) as string | null
export const reveal = (path: string) => revealItemInDir(path)

export function bytes(n: number | null | undefined) {
  if (n == null) return '–'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024
    i++
  }
  return `${i ? n.toFixed(1) : n} ${units[i]}`
}

export const when = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleString() : '–')
export const words = (value: string) => value.replace(/_/g, ' ')

export function Button({ tone = 'plain', ...props }: ButtonProps & { tone?: 'plain' | 'primary' | 'danger' }) {
  return <GlassButton variant={tone === 'plain' ? 'secondary' : tone} {...props} />
}

export function Panel({ title, actions, children }: { title?: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <section>
      {(title || actions) && (
        <header className="mb-2 flex min-h-6 flex-wrap items-center justify-between gap-2 px-1">
          {title && <h2 className="font-semibold">{title}</h2>}
          <div className="flex flex-wrap items-center gap-2">{actions}</div>
        </header>
      )}
      <Card>{children}</Card>
    </section>
  )
}

const toneOf: Record<string, SemanticTone> = {
  verified: 'positive', completed: 'positive', backported: 'positive', works: 'positive', pass: 'positive',
  partial: 'warning', interrupted: 'warning', unverified: 'warning', running: 'accent', PS5: 'accent', warning: 'warning',
  pending: 'warning', blocked: 'danger', failed: 'danger', fails: 'danger', fail: 'danger',
}

export function Badge({ value, label }: { value: string; label?: string }) {
  return <GlassBadge tone={toneOf[value] ?? 'neutral'}>{label ?? words(value)}</GlassBadge>
}

export function Notice({ tone = 'warn', children }: { tone?: 'warn' | 'bad' | 'info'; children: ReactNode }) {
  const Icon = tone === 'info' ? Info : TriangleAlert
  return (
    <div className="notice flex gap-2.5 rounded-xl bg-panel px-3.5 py-2.5">
      <Icon size={16} aria-hidden className={`mt-0.5 shrink-0 ${{ warn: 'text-warn', bad: 'text-bad', info: 'text-muted' }[tone]}`} />
      <div className="min-w-0 flex-1 break-words">{children}</div>
    </div>
  )
}

export function Empty({ children }: { children: ReactNode }) {
  return <p className="py-6 text-center text-muted">{children}</p>
}

export function Loading({ error, loading }: { error: string; loading: boolean }) {
  if (error) return <Notice tone="bad">{error}</Notice>
  return loading ? <Empty>Loading…</Empty> : null
}

export function Bar({ done, total }: { done: number; total: number }) {
  const percent = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0
  return (
    <div className="h-1.5 w-full overflow-hidden rounded-full bg-raised" role="progressbar" aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
      <div className="h-full bg-accent transition-[width]" style={{ width: `${percent}%` }} />
    </div>
  )
}

export function Facts({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className="divide-y divide-line">
      {items.map(([name, value]) => (
        <div key={name} className="flex justify-between gap-6 py-1.5 first:pt-0 last:pb-0">
          <dt className="shrink-0">{name}</dt>
          <dd className="min-w-0 text-right break-words text-muted select-text">{value ?? '–'}</dd>
        </div>
      ))}
    </dl>
  )
}

export function GameIcon({ game, size = 56 }: { game: { id: number; info: { has_icon: boolean } }; size?: number }) {
  const [src, setSrc] = useState<string | null>(null)
  useEffect(() => {
    setSrc(null)
    if (game.info.has_icon) api.gameIcon(game.id).then(setSrc, () => setSrc(null))
  }, [game.id, game.info.has_icon])
  const style = { width: size, height: size }
  return src ? (
    <img src={src} alt="" style={style} className="shrink-0 rounded-md object-cover" />
  ) : (
    <div style={style} className="grid shrink-0 place-items-center rounded-md bg-raised text-xs text-muted" aria-hidden>
      PS5
    </div>
  )
}

export const inside = (path: string, folder: string) => path === folder || [`/`, `\\`].some((slash) => path.startsWith(folder.replace(/[/\\]$/, '') + slash))
export const lastPart = (path: string) => path.split(/[/\\]/).filter(Boolean).pop() ?? path

export function FolderChips({ folders, disabled, onRemove }: { folders: string[]; disabled: boolean; onRemove: (folder: string) => void }) {
  return folders.map((folder) => (
    <span key={folder} title={folder} className="flex h-6 max-w-64 items-center gap-1.5 rounded-[7px] bg-panel pr-1 pl-2.5">
      <span className="truncate">{lastPart(folder)}</span>
      <button type="button" className="px-1 text-muted disabled:opacity-40" aria-label={`Remove ${folder} from the list`} disabled={disabled} onClick={() => onRemove(folder)}>×</button>
    </span>
  ))
}

export interface Sort<K> {
  by: K
  down: boolean
}

/** A column title that sorts the list; clicking it again turns the order around. */
export function SortHeader<K>({ by, label, sort, onSort, className }: { by: K; label: string; sort: Sort<K>; onSort: (sort: Sort<K>) => void; className?: string }) {
  const active = sort.by === by
  return (
    <th className={className} aria-sort={active ? (sort.down ? 'descending' : 'ascending') : undefined}>
      <button type="button" className="whitespace-nowrap hover:text-ink" onClick={() => onSort({ by, down: active && !sort.down })}>
        {label} {active && (sort.down ? '↓' : '↑')}
      </button>
    </th>
  )
}

/** Typing a letter jumps to the first row that starts with it, as in Finder. `names` are the rows in order. */
export function useJump(list: RefObject<HTMLElement | null>, names: string[], select: (index: number) => void) {
  useEffect(() => {
    const jump = (e: KeyboardEvent) => {
      const typing = (e.target as Element).closest?.('input:not([type=checkbox]), select, textarea, [contenteditable]')
      if (typing || e.metaKey || e.ctrlKey || e.altKey || e.key.length !== 1 || e.key === ' ' || !list.current?.offsetParent) return
      const index = names.findIndex((name) => name.toLowerCase().startsWith(e.key.toLowerCase()))
      if (index < 0) return
      select(index)
      list.current.querySelectorAll('tbody tr')[index].scrollIntoView({ block: 'start' })
    }
    window.addEventListener('keydown', jump)
    return () => window.removeEventListener('keydown', jump)
  })
}
