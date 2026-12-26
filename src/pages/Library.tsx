import { useState } from 'react'
import { api, type Game } from '../api'
import { Badge, Button, bytes, CleanupButton, confirmAction, ConvertButton, Empty, GameIcon, OneClickButton, useAction, useQueue, useShell } from '../ui'

const FILTERS: Record<string, (g: Game) => boolean> = {
  'All games': () => true,
  'No verified backup': (g) => g.status.backup !== 'verified',
  'Backed up': (g) => g.status.backup === 'verified',
  Backported: (g) => g.status.backport === 'backported',
  Packaged: (g) => g.status.package === 'verified',
  'Needs attention': (g) => g.status.needs_recovery || g.status.backport === 'partial' || g.info.warnings.length > 0,
}

const SORTS: Record<string, (a: Game, b: Game) => number> = {
  Title: (a, b) => a.info.title.localeCompare(b.info.title),
  'Title ID': (a, b) => a.key.localeCompare(b.key),
  SDK: (a, b) => (b.info.sdk_major ?? 0) - (a.info.sdk_major ?? 0),
  Size: (a, b) => b.info.size - a.info.size, // unmeasured games sort last
}

export function StatusBadges({ game }: { game: Game }) {
  const s = game.status
  return (
    <div className="flex flex-wrap gap-1">
      <Badge value={s.backup} label={`Backup: ${s.backup}`} />
      <Badge value={s.backport} label={s.backport === 'none' ? 'Not backported' : `${s.backport} · SDK ${s.target_sdk}`} />
      <Badge value={s.package} label={s.package === 'none' ? 'No package' : 'Package verified'} />
      {s.needs_recovery && <Badge value="failed" label="Needs recovery" />}
    </div>
  )
}

export default function Library() {
  const { games, go, addFolders } = useShell()
  const [search, setSearch] = useState('')
  const [filter, setFilter] = useState('All games')
  const [sort, setSort] = useState('Title')
  const [marked, setMarked] = useState<number[]>([])
  const [target, setTarget] = useState(4)
  const act = useAction()
  const queue = useQueue()

  const needle = search.trim().toLowerCase()
  const shown = games
    .filter(FILTERS[filter])
    .filter((g) => !needle || `${g.info.title} ${g.key} ${g.info.content_id} ${g.info.path}`.toLowerCase().includes(needle))
    .sort(SORTS[sort])
  const chosen = marked.filter((id) => games.some((g) => g.id === id))

  if (!games.length)
    return (
      <Empty>
        No games yet. Drop an extracted game folder here, or{' '}
        <Button tone="primary" onClick={addFolders}>choose folders</Button>
      </Empty>
    )

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <input type="search" placeholder="Search title, ID or path" aria-label="Search" value={search} onChange={(e) => setSearch(e.target.value)} className="w-72" />
        <select aria-label="Filter" value={filter} onChange={(e) => setFilter(e.target.value)}>
          {Object.keys(FILTERS).map((f) => <option key={f}>{f}</option>)}
        </select>
        <select aria-label="Sort by" value={sort} onChange={(e) => setSort(e.target.value)}>
          {Object.keys(SORTS).map((s) => <option key={s}>{s}</option>)}
        </select>
        <Button onClick={() => setMarked(chosen.length === shown.length ? [] : shown.map((g) => g.id))}>
          {chosen.length === shown.length && shown.length ? 'Clear selection' : 'Select all shown'}
        </Button>
      </div>

      {chosen.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 rounded-md border border-accent bg-panel px-3 py-2">
          <span>{chosen.length} selected</span>
          <ConvertButton gameIds={chosen} go={() => go('queue')} />
          <Button onClick={() => queue(chosen, { kind: 'backup' })}>Back up</Button>
          <select aria-label="Target SDK for selected games" value={target} onChange={(e) => setTarget(Number(e.target.value))}>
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
            Backport + Build FPKG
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
            Build FPKG
          </Button>
          <Button onClick={() => act(() => Promise.all(chosen.map(api.rescan)), 'Rescanned')}>Rescan</Button>
          <Button
            tone="danger"
            onClick={async () => {
              if (await confirmAction('Remove the selected games from the library? No files are deleted.', 'Remove from library')) {
                await act(() => Promise.all(chosen.map(api.removeGame)), 'Removed from the library')
                setMarked([])
              }
            }}
          >
            Remove from library
          </Button>
        </div>
      )}

      {!shown.length && <Empty>No game matches this search and filter.</Empty>}
      <ul className="grid gap-3 xl:grid-cols-2">
        {shown.map((game) => (
          <li key={game.id} className="flex gap-3 rounded-lg border border-line bg-panel p-3">
            <input
              type="checkbox"
              aria-label={`Select ${game.info.title}`}
              checked={chosen.includes(game.id)}
              onChange={(e) => setMarked(e.target.checked ? [...chosen, game.id] : chosen.filter((id) => id !== game.id))}
              className="mt-1 self-start"
            />
            <GameIcon game={game} size={72} />
            <div className="min-w-0 flex-1 space-y-1">
              <button className="block max-w-full truncate text-left font-semibold hover:text-accent-soft" onClick={() => go('game', game.id)}>
                {game.info.title}
              </button>
              <div className="text-muted">
                {game.key} · v{game.info.version ?? '?'} · SDK {game.info.sdk_major ?? '?'} · {game.info.measured ? bytes(game.info.size) : 'size not measured'}
              </div>
              <div className="truncate text-xs text-muted" title={game.info.path}>{game.info.path}</div>
              <StatusBadges game={game} />
              <div className="flex flex-wrap gap-2">
                <ConvertButton gameIds={[game.id]} go={() => go('queue')} />
                <OneClickButton gameId={game.id} go={() => go('queue')} />
                <CleanupButton gameId={game.id} ready={game.status.package === 'verified'} />
              </div>
            </div>
          </li>
        ))}
      </ul>
    </div>
  )
}
