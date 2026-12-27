import { getCurrentWebview } from '@tauri-apps/api/webview'
import {
  Archive, ArrowDownToLine, Boxes, FileArchive, FilePen, FolderPlus, Gamepad2, Hammer, Info, LayoutGrid, ListOrdered, Package, PanelLeft, PencilLine, Radio, RotateCcw,
  Network, ScrollText, Settings as SettingsIcon, type LucideIcon,
} from 'lucide-react'
import { isMac, isTauri, listen, open } from './platform'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, type Game } from './api'
import Backport from './pages/Backport'
import Backups from './pages/Backups'
import Builder from './pages/Builder'
import Compressor from './pages/Compressor'
import Dashboard from './pages/Dashboard'
import ExploitHost from './pages/ExploitHost'
import FtpClient from './pages/FtpClient'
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
import { Bar, ShellContext, type Page, type Shell, words } from './ui'

/** The sidebar. Digits are the Ctrl/Cmd shortcuts of the original app. */
const GROUPS: [string, [Page, string, LucideIcon, string?][]][] = [
  ['Packages', [
    ['pkg', 'PKG Manager', Package, '1'],
    ['renamer', 'PKG Renamer', PencilLine, '3'],
  ]],
  ['PS5 Games', [
    ['dashboard', 'Dashboard', LayoutGrid, '7'],
    ['library', 'Game Library', Gamepad2],
    ['backport', 'Backport', ArrowDownToLine],
    ['modifications', 'Modifications', FilePen],
    ['backups', 'Backup Manager', Archive],
    ['restore', 'Restore Manager', RotateCcw],
    ['builder', 'FPKG Builder', Hammer],
    ['queue', 'Build Queue', ListOrdered],
    ['packages', 'Package Manager', Boxes],
    ['logs', 'Logs', ScrollText],
  ]],
  ['Console', [
    ['exploit', 'Exploit Host', Radio],
    ['ftp', 'FTP Client', Network],
    ['compressor', 'PS5 Compressor', FileArchive],
  ]],
  ['App', [
    ['settings', 'Settings', SettingsIcon],
    ['about', 'About', Info],
  ]],
]
const NAV = GROUPS.flatMap(([, pages]) => pages)
const KEPT: Page[] = ['pkg', 'renamer']

const PAGES: Record<Page, () => React.ReactNode> = {
  pkg: PkgManager, renamer: Renamer, dashboard: Dashboard, library: Library, game: GameDetails, backport: Backport, modifications: Modifications,
  backups: Backups, restore: Restore, builder: Builder, queue: Queue, packages: Packages, logs: Logs, exploit: ExploitHost, ftp: FtpClient, compressor: Compressor,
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
      const section = NAV.find(([, , , digit]) => digit === e.key)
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
  const title = NAV.find(([id]) => id === page)?.[1] ?? 'Game'

  return (
    <ShellContext.Provider value={shell}>
      <div className="flex h-screen select-none">
        {navOpen && (
          <nav className="flex w-56 shrink-0 flex-col border-r border-line" aria-label="Sections">
            {/* Room for the window buttons; also moves the window. */}
            {isMac && <div data-tauri-drag-region className="h-[52px] shrink-0" />}
            <div className="min-h-0 flex-1 overflow-auto px-2.5 pt-2 pb-3">
              {GROUPS.map(([group, pages]) => (
                <div key={group} className="mb-4">
                  <h2 className="mb-1 px-2 text-xs font-semibold text-muted">{group}</h2>
                  {pages.map(([id, label, Icon, digit]) => {
                    const active = page === id || (page === 'game' && id === 'library')
                    return (
                      <button
                        key={id}
                        type="button"
                        aria-current={active ? 'page' : undefined}
                        title={digit && `${isMac ? '⌘' : 'Ctrl+'}${digit}`}
                        onClick={() => setPage(id)}
                        className={`flex h-8 w-full items-center gap-2 rounded-lg px-2 text-left font-medium ${active ? 'bg-raised' : ''}`}
                      >
                        <Icon size={17} strokeWidth={1.75} aria-hidden className="text-accent" />
                        <span className="min-w-0 flex-1 truncate">{label}</span>
                        {id === 'queue' && running.length > 0 && <span className="text-xs text-muted">{running.length}</span>}
                      </button>
                    )
                  })}
                </div>
              ))}
            </div>
          </nav>
        )}
        <div className="flex min-w-0 flex-1 flex-col bg-canvas">
          <header data-tauri-drag-region className={`flex h-[52px] shrink-0 items-center gap-3 border-b border-line bg-bar pr-3 ${isMac && !navOpen ? 'pl-24' : 'pl-3'}`}>
            <button type="button" className="tool w-9 justify-center px-0" aria-label={navOpen ? 'Hide sidebar' : 'Show sidebar'} aria-expanded={navOpen} title={isMac ? '⌘B' : 'Ctrl+B'} onClick={() => setNavOpen(!navOpen)}>
              <PanelLeft size={17} strokeWidth={1.75} aria-hidden />
            </button>
            <h1 data-tauri-drag-region className="min-w-0 flex-1 truncate text-[15px] font-bold">{title}</h1>
            {!kept && (
              <button type="button" className="tool" onClick={addFolders} disabled={scanning}>
                <FolderPlus size={17} strokeWidth={1.75} aria-hidden />
                {scanning ? (scan ? `Scanning ${scan.done} / ${scan.total}…` : 'Scanning…') : 'Add game folder…'}
              </button>
            )}
          </header>
          <main className="flex-1 overflow-auto p-5 select-text">
            {/* These keep their scan and choices while another section is open. */}
            {KEPT.map((id) => {
              const Kept = PAGES[id]
              return <div key={id} hidden={page !== id}><Kept /></div>
            })}
            {!kept && <Current />}
          </main>
          {running.length > 0 && (
            <footer className="space-y-2 border-t border-line bg-bar px-5 py-2">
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
        <div className="fixed right-4 bottom-4 z-10 w-96 space-y-2" aria-live="polite">
          {notices.map((n) => (
            <div key={n.id} className={`flex gap-3 rounded-[14px] border border-line bg-bar px-3.5 py-2.5 shadow-lg ${n.tone === 'bad' ? 'text-bad' : ''}`}>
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
