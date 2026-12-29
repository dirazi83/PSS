import { useEffect, useMemo, useRef, useState } from 'react'
import { SearchField, SegmentedControl } from 'open-glass-ui'
import { api, type Game } from '../api'
import { listen } from '../platform'
import { studio } from '../studio'
import { Badge, Button, bytes, confirmAction, ConvertButton, Empty, Facts, FolderChips, GameIcon, inside, OneClickButton, Panel, pickFolder, reveal, type Sort, SortHeader, useAction, useDrop, useJump, useQueue, useShell } from '../ui'
import GameTools, { type Tool } from './GameTools'

const FILTERS = {
  All: () => true,
  'Not backed up': (g) => g.status.backup !== 'verified',
  Backported: (g) => g.status.backport === 'backported',
  Packaged: (g) => g.status.package === 'verified',
  'Needs attention': (g) => g.status.needs_recovery || g.status.missing || g.status.backport === 'partial' || g.info.warnings.length > 0,
} satisfies Record<string, (g: Game) => boolean>
type Filter = keyof typeof FILTERS

const COLUMNS = {
  Title: (g) => g.info.title,
  'Title ID': (g) => g.key,
  Version: (g) => g.info.version ?? '',
  SDK: (g) => g.info.sdk_major ?? 0,
  Size: (g) => g.info.size,
} satisfies Record<string, (g: Game) => string | number>
type Column = keyof typeof COLUMNS
/** Left out of small windows so the status fits; both are in the details. */
const WIDE = 'hidden min-[1150px]:table-cell'

/** Only what has happened so far, so a new game shows nothing. */
export function StatusBadges({ game }: { game: Game }) {
  const s = game.status
  return (
    <div className="flex flex-wrap gap-1 empty:hidden">
      {s.missing && <Badge value="failed" label="Folder not found" />}
      {s.needs_recovery && <Badge value="failed" label="Needs recovery" />}
      {s.backup !== 'none' && <Badge value={s.backup} label={s.backup === 'verified' ? 'Backed up' : `Backup ${s.backup}`} />}
      {s.backport !== 'none' && <Badge value={s.backport} label={`${s.backport === 'partial' ? 'Partly backported' : 'Backported'} · SDK ${s.target_sdk}`} />}
      {s.package !== 'none' && <Badge value={s.package} label="Package ready" />}
    </div>
  )
}

export default function Games() {
  const { games, notify, refresh, go } = useShell()
  const act = useAction()
  const queue = useQueue()
  const [saved, setSaved] = useState<string[]>()
  const [scanning, setScanning] = useState(false)
  const [progress, setProgress] = useState<{ done: number; total: number }>()
  const [filter, setFilter] = useState<Filter>('All')
  const [search, setSearch] = useState('')
  const [sort, setSort] = useState<Sort<Column>>({ by: 'Title', down: false })
  const [selectedId, setSelected] = useState<number>()
  const [marked, setMarked] = useState<number[]>([])
  const [target, setTarget] = useState(4)
  const [tool, setTool] = useState<Tool>()
  const list = useRef<HTMLDivElement>(null)

  useEffect(() => {
    studio.config('ps5').then((c) => Array.isArray(c.folders) && setSaved(c.folders as string[]), (e) => notify(String(e), 'bad'))
    const stop = listen<{ done: number; total: number }>('scan-progress', ({ payload }) => setProgress(payload))
    return () => {
      stop.then((off) => off())
    }
  }, [notify])

  // Games added before folders were remembered are listed by their own folder.
  const folders = saved ?? games.map((g) => g.info.path)
  const keep = (next: string[]) => {
    setSaved(next)
    studio.saveConfig('ps5', { folders: next }).catch((e) => notify(String(e), 'bad'))
  }

  /** Returns the folders that hold games. */
  const scan = async (paths: string[]) => {
    setScanning(true)
    setProgress(undefined)
    try {
      const { added, errors } = await api.addFolders(paths)
      if (added.length) notify(`Found ${added.length} game(s)`)
      if (errors.length) notify(errors.slice(0, 3).join('\n'), 'bad')
      if (added.length === 1) setSelected(added[0])
      return paths.filter((path) => !errors.some((error) => error.startsWith(`${path}: `)))
    } catch (error) {
      notify(String(error), 'bad')
      return []
    } finally {
      setScanning(false)
      refresh()
    }
  }
  const add = async (paths: string[]) => {
    const found = await scan(paths)
    if (found.length) keep([...new Set([...folders.filter((f) => !found.some((path) => inside(f, path))), ...found])])
  }
  const choose = async () => {
    const folder = await pickFolder('Choose a game folder, or a folder that contains game folders')
    if (folder) add([folder])
  }
  const remove = async (folder: string) => {
    const next = folders.filter((f) => f !== folder)
    const gone = games.filter((g) => inside(g.info.path, folder) && !next.some((f) => inside(g.info.path, f)))
    if (gone.length && !(await confirmAction(`Take this folder and its ${gone.length} game(s) off the list? No files are deleted.`, 'Remove folder'))) return
    keep(next)
    act(() => Promise.all(gone.map((g) => api.removeGame(g.id))))
  }
  useDrop('games', (paths) => {
    setTool(undefined)
    if (!scanning) add(paths)
  })

  const rows = useMemo(() => {
    const text = search.trim().toLowerCase()
    const value = COLUMNS[sort.by]
    return games
      .filter((g) => FILTERS[filter](g) && (!text || `${g.info.title} ${g.key} ${g.info.content_id} ${g.info.path}`.toLowerCase().includes(text)))
      .sort((a, b) => {
        const [x, y] = [value(a), value(b)]
        const order = typeof x === 'number' ? x - (y as number) : x.localeCompare(y as string, undefined, { numeric: true })
        return sort.down ? -order : order
      })
  }, [games, filter, search, sort])
  useJump(list, rows.map((g) => g.info.title), (index) => setSelected(rows[index].id))

  const selected = games.find((g) => g.id === selectedId)
  // Only ticked games that the filters show are ever acted on.
  const chosen = rows.filter((g) => marked.includes(g.id)).map((g) => g.id)

  if (selected && tool) return <GameTools key={selected.id} game={selected} tool={tool} show={setTool} onClose={() => setTool(undefined)} />

  return (
    <div className="flex h-full flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <FolderChips folders={folders} disabled={scanning} onRemove={remove} />
        <Button disabled={scanning} onClick={choose}>Add folder…</Button>
        <span className="flex-1" />
        <Button tone="primary" disabled={scanning || !folders.length} onClick={() => scan(folders)}>
          {scanning ? (progress ? `Scanning ${progress.done} / ${progress.total}…` : 'Scanning…') : games.length ? 'Rescan' : 'Scan'}
        </Button>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <SegmentedControl
          aria-label="Status"
          value={filter}
          onValueChange={setFilter}
          items={(Object.keys(FILTERS) as Filter[]).map((value) => ({ value, label: `${value} (${games.filter(FILTERS[value]).length})` }))}
        />
        <div className="min-w-48 flex-1">
          <SearchField label="Filter games" value={search} onValueChange={setSearch} placeholder="Filter by title, ID or path" />
        </div>
      </div>

      {chosen.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 rounded-[14px] bg-panel px-3 py-2">
          <span>{chosen.length} ticked</span>
          <ConvertButton gameIds={chosen} go={() => go('queue')} />
          <Button onClick={() => queue(chosen, { kind: 'backup' })}>Back up</Button>
          <select aria-label="Target SDK for the ticked games" value={target} onChange={(e) => setTarget(Number(e.target.value))}>
            {[1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((n) => <option key={n} value={n}>SDK {n}</option>)}
          </select>
          <Button
            tone="primary"
            onClick={async () => {
              await queue(chosen, { kind: 'backport_and_build', target_sdk: target })
              setMarked([])
              go('queue')
            }}
          >
            Backport + Build
          </Button>
          <Button
            onClick={async () => {
              if (await confirmAction(`Backport ${chosen.length} game(s) to SDK ${target}? Only working copies are changed.`, 'Batch backport'))
                queue(chosen, { kind: 'backport', options: { target_sdk: target, fakelib: null, fake_sign: false, allow_blocked: false } })
            }}
          >
            Backport
          </Button>
          <Button onClick={() => queue(chosen, { kind: 'build', options: { source: 'working', output_dir: null, file_name: null, passcode: '', overwrite: false } })}>
            Build
          </Button>
          <Button onClick={() => act(() => Promise.all(chosen.map(api.rescan)), 'Rescanned')}>Full rescan</Button>
          <Button
            tone="danger"
            onClick={async () => {
              if (await confirmAction(`Take ${chosen.length} game(s) off the list? No files are deleted.`, 'Remove from the list')) {
                await act(() => Promise.all(chosen.map(api.removeGame)), 'Removed from the list')
                setMarked([])
              }
            }}
          >
            Remove from list
          </Button>
        </div>
      )}

      {/* The list and the details scroll separately, so the details stay in view. */}
      <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_16rem] gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <div ref={list} className="overflow-auto rounded-[14px] border border-line px-2 pb-2">
          {rows.length ? (
            <table>
              <thead className="sticky top-0 z-1 bg-canvas">
                <tr>
                  <th><input type="checkbox" aria-label="Tick all shown" checked={chosen.length === rows.length} onChange={(e) => setMarked(e.currentTarget.checked ? rows.map((g) => g.id) : [])} /></th>
                  {(Object.keys(COLUMNS) as Column[]).map((column) => <SortHeader key={column} by={column} label={column} className={column === 'Version' || column === 'Size' ? WIDE : undefined} sort={sort} onSort={setSort} />)}
                  <th>Status</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((g) => (
                  <tr
                    key={g.id}
                    className="scroll-mt-9"
                    data-selected={selectedId === g.id || undefined}
                    onClick={() => setSelected(g.id)}
                    onDoubleClick={() => setTool('Overview')}
                  >
                    <td onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
                      <input type="checkbox" aria-label={`Tick ${g.info.title}`} checked={marked.includes(g.id)} onChange={(e) => setMarked(e.currentTarget.checked ? [...marked, g.id] : marked.filter((id) => id !== g.id))} />
                    </td>
                    <td><button type="button" className="text-left font-medium" aria-pressed={selectedId === g.id}>{g.info.title}</button></td>
                    <td>{g.key}</td>
                    <td className={WIDE}>{g.info.version ?? '–'}</td>
                    <td>{g.info.sdk_major ?? '–'}</td>
                    <td className={`whitespace-nowrap ${WIDE}`}>{g.info.measured ? bytes(g.info.size) : '–'}</td>
                    <td><StatusBadges game={g} /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <Empty>{scanning ? 'Scanning…' : games.length ? 'Nothing matches here.' : folders.length ? 'Press Scan to read your folders.' : 'Add the folder that holds your extracted PS5 games, or drop it here. For .pkg files, use PKG Manager.'}</Empty>
          )}
        </div>

        <aside key={selectedId} className="overflow-auto">
          <Panel title="Details" actions={selected && (
            <>
              <Button size="small" onClick={() => reveal(selected.info.path)}>Show folder</Button>
              <Button size="small" onClick={() => setTool('Overview')}>All tools…</Button>
            </>
          )}>
            {selected ? (
              <div className="space-y-4">
                <div className="flex justify-center"><GameIcon game={selected} size={200} /></div>
                <StatusBadges game={selected} />
                <div className="grid gap-2">
                  <OneClickButton gameId={selected.id} go={() => go('queue')} />
                  <ConvertButton gameIds={[selected.id]} go={() => go('queue')} />
                </div>
                <Facts
                  items={(
                    [
                      ['Title', selected.info.title], ['Title ID', selected.info.title_id], ['Content ID', selected.info.content_id], ['Version', selected.info.version],
                      ['SDK', selected.info.sdk_major], ['Required firmware', selected.info.required_firmware],
                      ['Size', selected.info.measured ? bytes(selected.info.size) : 'Not measured yet'], ['Path', selected.info.path],
                    ] as [string, string | number | null][]
                  ).filter(([, value]) => value)}
                />
              </div>
            ) : (
              <Empty>Select a game to see its cover, details and tools.</Empty>
            )}
          </Panel>
        </aside>
      </div>
    </div>
  )
}
