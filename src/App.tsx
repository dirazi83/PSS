import { getCurrentWebview } from '@tauri-apps/api/webview'
import { isTauri, listen, open } from './platform'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, type Game } from './api'
import Backport from './pages/Backport'
import Backups from './pages/Backups'
import Builder from './pages/Builder'
import Dashboard from './pages/Dashboard'
import GameDetails from './pages/GameDetails'
import Library from './pages/Library'
import Logs from './pages/Logs'
import Modifications from './pages/Modifications'
import Packages from './pages/Packages'
import PkgManager from './pages/PkgManager'
import Queue from './pages/Queue'
import Renamer from './pages/Renamer'
import Restore from './pages/Restore'
import Settings, { About } from './pages/Settings'
import { Bar, Button, ShellContext, type Page, type Shell, words } from './ui'

/** The PlayStation Studio sections. Digits are the Ctrl/Cmd shortcuts of the original app. */
const SECTIONS: [Page, string, string][] = [
  ['pkg', 'PKG Manager', '1'],
  ['renamer', 'PKG Renamer', '3'],
  ['dashboard', 'PS5 Games', '7'],
]
const KEPT: Page[] = ['pkg', 'renamer']

/** Pages of the PS5 Games section. */
const NAV: [Page, string][] = [
  ['dashboard', 'Dashboard'],
  ['library', 'Game Library'],
  ['backport', 'Backport'],
  ['modifications', 'Modifications'],
  ['backups', 'Backup Manager'],
  ['restore', 'Restore Manager'],
  ['builder', 'FPKG Builder'],
  ['queue', 'Build Queue'],
  ['packages', 'Package Manager'],
  ['logs', 'Logs'],
  ['settings', 'Settings'],
  ['about', 'About'],
]

const PAGES: Record<Page, () => React.ReactNode> = {
  pkg: PkgManager, renamer: Renamer, dashboard: Dashboard, library: Library, game: GameDetails, backport: Backport, modifications: Modifications,
  backups: Backups, restore: Restore, builder: Builder, queue: Queue, packages: Packages, logs: Logs,
  settings: Settings, about: About,
}

export default function App() {
  const [page, setPage] = useState<Page>('pkg')
  const [selected, setSelected] = useState<number | null>(null)
  const [games, setGames] = useState<Game[]>([])
  const [tick, setTick] = useState(0)
  const [notices, setNotices] = useState<{ id: number; message: string; tone: 'good' | 'bad' }[]>([])
  const [progress, setProgress] = useState<Shell['progress']>({})
  const [running, setRunning] = useState<{ id: number; kind: string; key: string }[]>([])
  const [scanning, setScanning] = useState(false)
  const [scan, setScan] = useState<{ done: number; total: number }>()

  const [navOpen, setNavOpen] = useState(true)
  const drops: Shell['drops'] = useRef({})
  const current = useRef(page)
  current.current = page
  const kept = KEPT.includes(page)

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return
      const section = SECTIONS.find(([, , digit]) => digit === e.key)
      if (section) setPage(section[0])
      else if (e.key === 'b') setNavOpen((shown) => !shown)
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const refresh = useCallback(() => setTick((t) => t + 1), [])
  const notify = useCallback((message: string, tone: 'good' | 'bad' = 'good') => {
    const id = Date.now() + Math.random()
    setNotices((list) => [...list.slice(-3), { id, message, tone }])
    if (tone === 'good') setTimeout(() => setNotices((list) => list.filter((n) => n.id !== id)), 4000)
  }, [])

  const add = useCallback(
    async (paths: string[]) => {
      if (!paths.length) return
      setScanning(true)
      setScan(undefined)
      try {
        const result = await api.addFolders(paths)
        if (result.added.length) notify(`Added or updated ${result.added.length} game(s)`)
        result.errors.forEach((error) => notify(error, 'bad'))
        if (result.added.length === 1) setSelected(result.added[0])
        if (result.added.length) setPage('library')
      } catch (error) {
        notify(String(error), 'bad')
      } finally {
        setScanning(false)
        setScan(undefined)
        refresh()
      }
    },
    [notify, refresh],
  )

  const addFolders = useCallback(async () => {
    const chosen = await open({ directory: true, multiple: true, title: 'Choose game folders, or a folder that contains them' })
    if (chosen) await add(Array.isArray(chosen) ? chosen : [chosen])
  }, [add])

  useEffect(() => {
    api.library().then(setGames, (e) => notify(String(e), 'bad'))
    api.jobs().then(({ jobs }) => setRunning(jobs.filter((j) => j.status === 'running')), () => {})
  }, [tick, notify])

  useEffect(() => {
    const stops: Promise<() => void>[] = [
      listen('queue-changed', refresh),
      listen<{ done: number; total: number }>('scan-progress', ({ payload }) => setScan(payload)),
      listen<{ job_id: number; done: number; total: number; current: string }>('progress', ({ payload }) =>
        setProgress((all) => ({ ...all, [payload.job_id]: payload })),
      ),
    ]
    if (isTauri) {
      stops.push(getCurrentWebview().onDragDropEvent(({ payload }) => {
        if (payload.type !== 'drop' || !payload.paths.length) return
        const own = drops.current[current.current]
        if (own) own(payload.paths)
        else add(payload.paths)
      }))
    }
    return () => stops.forEach((stop) => stop.then((off) => off()))
  }, [add, refresh])

  const shell: Shell = useMemo(
    () => ({
      tick, refresh, games, selected, notify, addFolders, progress, drops,
      select: setSelected,
      go: (next, gameId) => {
        if (gameId !== undefined) setSelected(gameId)
        setPage(next)
      },
    }),
    [tick, refresh, games, selected, notify, addFolders, progress],
  )

  const Current = PAGES[page]
  const title = NAV.find(([id]) => id === page)?.[1] ?? SECTIONS.find(([id]) => id === page)?.[1] ?? 'Game'

  return (
    <ShellContext.Provider value={shell}>
      <div className="flex h-screen flex-col select-none">
        <nav className="flex items-center gap-2 border-b border-line bg-panel px-4 py-2" aria-label="Sections">
          <span className="mr-3 text-base font-bold whitespace-nowrap">PlayStation Studio</span>
          {navOpen ? (
            <div className="flex min-w-0 flex-1 gap-1 overflow-x-auto p-1">
              {SECTIONS.map(([id, label, digit]) => {
                const active = id === 'dashboard' ? !kept : page === id
                return (
                  <Button key={id} variant={active ? 'primary' : 'quiet'} aria-current={active ? 'page' : undefined} title={`Ctrl+${digit}`} onClick={() => setPage(id)}>
                    {label}
                    {id === 'dashboard' && running.length > 0 && ` (${running.length})`}
                  </Button>
                )
              })}
            </div>
          ) : (
            <span className="flex-1 text-muted">{title}</span>
          )}
          <Button variant="quiet" aria-expanded={navOpen} title="Ctrl+B" onClick={() => setNavOpen(!navOpen)}>{navOpen ? 'Hide menu' : 'Show menu'}</Button>
        </nav>
        <div className="flex min-h-0 flex-1">
          {!kept && (
            <nav className="w-52 shrink-0 overflow-auto border-r border-line bg-panel p-3" aria-label="PS5 Games">
              {NAV.map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  aria-current={page === id ? 'page' : undefined}
                  onClick={() => setPage(id)}
                  className={`mb-0.5 block w-full rounded-xl px-3 py-1.5 text-left transition ${
                    page === id || (page === 'game' && id === 'library') ? 'bg-accent text-white' : 'text-muted hover:bg-raised hover:text-ink'
                  }`}
                >
                  {label}
                  {id === 'queue' && running.length > 0 && <span className="float-right text-xs">{running.length}</span>}
                </button>
              ))}
            </nav>
          )}
          <div className="flex min-w-0 flex-1 flex-col">
          <header className="flex items-center justify-between gap-3 border-b border-line px-6 py-3">
            <h1 className="text-lg font-semibold">{title}</h1>
            {!kept && (
              <Button tone="primary" onClick={addFolders} disabled={scanning}>
                {scanning ? (scan ? `Scanning ${scan.done} / ${scan.total}…` : 'Scanning…') : 'Add game folder'}
              </Button>
            )}
          </header>
          <main className="flex-1 overflow-auto p-6 select-text">
            {/* These keep their scan and choices while another section is open. */}
            {KEPT.map((id) => {
              const Kept = PAGES[id]
              return <div key={id} hidden={page !== id}><Kept /></div>
            })}
            {!kept && <Current />}
          </main>
          {running.length > 0 && (
            <footer className="space-y-2 border-t border-line bg-panel px-6 py-2">
              {running.map((job) => {
                const p = progress[job.id]
                return (
                  <div key={job.id}>
                    <div className="mb-1 flex justify-between gap-4 text-xs text-muted">
                      <span className="truncate">
                        {job.key} · {words(job.kind)} {p?.current && `· ${p.current}`}
                      </span>
                      <button className="text-bad underline" onClick={() => api.cancelJob(job.id).catch((e) => notify(String(e), 'bad'))}>
                        Cancel
                      </button>
                    </div>
                    <Bar done={p?.done ?? 0} total={p?.total ?? 0} />
                  </div>
                )
              })}
            </footer>
          )}
        </div>
        </div>
        <div className="fixed right-4 bottom-4 z-10 w-96 space-y-2" aria-live="polite">
          {notices.map((n) => (
            <div key={n.id} className={`flex gap-3 rounded-md border bg-raised px-3 py-2 shadow-lg ${n.tone === 'bad' ? 'border-bad text-bad' : 'border-good/50'}`}>
              <span className="min-w-0 flex-1 break-words select-text">{n.message}</span>
              <button aria-label="Dismiss" onClick={() => setNotices((list) => list.filter((x) => x.id !== n.id))}>
                ×
              </button>
            </div>
          ))}
        </div>
      </div>
    </ShellContext.Provider>
  )
}
