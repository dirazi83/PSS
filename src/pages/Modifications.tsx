import { useEffect, useState } from 'react'
import { api, type Compare, type Game } from '../api'
import { Badge, Button, bytes, confirmAction, Empty, Facts, ForGame, Loading, Panel, pickFolder, reveal, useLoad, useQueue, useShell, when, words } from '../ui'
import { PreviewPanel } from './Restore'

export default function Modifications() {
  return <ForGame>{(game) => <Manager game={game} />}</ForGame>
}

function Manager({ game }: { game: Game }) {
  const queue = useQueue()
  const view = useLoad(() => api.workspace(game.id), [game.id])
  const [label, setLabel] = useState('')
  if (!view.data) return <Loading error={view.error} loading={view.loading} />
  const working = view.data.working
  if (!working)
    return (
      <Panel title="Working copy">
        {view.data.working_error && <p className="text-bad">{view.data.working_error}</p>}
        <p className="mb-3 text-muted">Changes happen in a working copy made from a verified backup. One is created from the newest backup, or a backup is made first.</p>
        <Button tone="primary" onClick={() => queue([game.id], { kind: 'create_working', backup_id: null })}>Create working copy</Button>
      </Panel>
    )
  return (
    <>
      <Panel
        title="Working copy"
        actions={
          <>
            <Button onClick={() => reveal(working.path)}>Show files</Button>
            <Button
              onClick={async () => {
                const folder = await pickFolder('Folder whose files should be copied over the working copy')
                if (folder && (await confirmAction(`Copy every file from\n${folder}\nover the working copy? A snapshot is taken first.`, 'Apply modifications')))
                  queue([game.id], { kind: 'overlay', folder })
              }}
            >
              Apply modification folder…
            </Button>
          </>
        }
      >
        <Facts items={[['Based on', working.backup_id], ['Created', when(working.created_at)], ['Operations', working.operations.length]]} />
        <form
          className="mt-3 flex gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            queue([game.id], { kind: 'snapshot', label: label.trim() || 'manual snapshot' })
            setLabel('')
          }}
        >
          <input aria-label="Snapshot name" placeholder="Snapshot name" value={label} onChange={(e) => setLabel(e.target.value)} />
          <Button type="submit">Save snapshot</Button>
        </form>
      </Panel>
      <ChangeList game={game} />
      <Panel title="Operation history">
        {!working.operations.length ? <Empty>No operations yet.</Empty> : (
          <table>
            <thead><tr><th>Started</th><th>Operation</th><th>Status</th><th>Files</th><th>Error</th></tr></thead>
            <tbody>
              {[...working.operations].reverse().map((o) => (
                <tr key={o.id}>
                  <td>{when(o.started_at)}</td>
                  <td>{words(o.operation)}{o.target_sdk ? ` · SDK ${o.target_sdk}` : ''}</td>
                  <td><Badge value={o.status} /></td><td>{o.files_modified.length}</td><td className="text-bad">{o.error}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </>
  )
}

export function ChangeList({ game }: { game: Game }) {
  const [full, setFull] = useState(false)
  const [marked, setMarked] = useState<string[]>([])
  const [compare, setCompare] = useState<Compare>()
  const [restoring, setRestoring] = useState<string[]>()
  const changes = useLoad(() => api.changes(game.id, full), [game.id, full])
  // A comparison describes the files as they were; drop it once they change.
  const { tick, notify } = useShell()
  useEffect(() => setCompare(undefined), [tick])
  const list = changes.data ?? []
  const chosen = marked.filter((p) => list.some((c) => c.path === p))
  const short = (sha: string | null) => <span title={sha ?? undefined} className="font-mono text-xs">{sha?.slice(0, 12) ?? '–'}</span>
  return (
    <>
      <Panel
        title="Modified files"
        actions={
          <>
            <label className="flex items-center gap-2 text-muted">
              <input type="checkbox" checked={full} onChange={(e) => setFull(e.target.checked)} />
              Hash every file
            </label>
            <Button disabled={!chosen.length} onClick={() => setRestoring(chosen)}>Restore selected ({chosen.length})</Button>
          </>
        }
      >
        {!changes.data ? <Loading error={changes.error} loading={changes.loading} /> : !list.length ? (
          <Empty>The working copy matches the original.</Empty>
        ) : (
          <table>
            <thead>
              <tr>
                <th><input type="checkbox" aria-label="Select all files" checked={chosen.length === list.length} onChange={(e) => setMarked(e.target.checked ? list.map((c) => c.path) : [])} /></th>
                <th>File</th><th>Change</th><th>Size</th><th>SHA-256 original / current</th><th>Modified</th><th>By</th><th></th>
              </tr>
            </thead>
            <tbody>
              {list.map((c) => (
                <tr key={c.path}>
                  <td><input type="checkbox" aria-label={`Select ${c.path}`} checked={chosen.includes(c.path)} onChange={(e) => setMarked(e.target.checked ? [...chosen, c.path] : chosen.filter((p) => p !== c.path))} /></td>
                  <td className="break-all">{c.path}</td>
                  <td><Badge value={c.status} />{c.unexpected && <Badge value="warning" label="unexpected" />}</td>
                  <td className="whitespace-nowrap">{bytes(c.original_size)} → {bytes(c.current_size)}</td>
                  <td>{short(c.original_sha256)}<br />{short(c.current_sha256)}</td>
                  <td>{when(c.modified_at)}</td>
                  <td>{c.operation ? words(c.operation) : 'outside the app'}</td>
                  <td><Button onClick={() => api.compare(game.id, c.path).then(setCompare, (e) => notify(String(e), 'bad'))}>Compare</Button></td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
      {restoring && <PreviewPanel game={game} restore={{ mode: 'files', paths: restoring }} onClose={() => setRestoring(undefined)} />}
      {compare && (
        <Panel title={`Comparison: ${compare.path}`} actions={<Button onClick={() => setCompare(undefined)}>Close</Button>}>
          <Facts
            items={[
              ['Original size', bytes(compare.original_size)],
              ['Current size', bytes(compare.current_size)],
              ['Differing bytes', compare.differing_bytes],
              ['First difference', compare.first_difference == null ? 'none' : `offset 0x${compare.first_difference.toString(16)}`],
              ['Original from there', <code>{compare.original_hex || '–'}</code>],
              ['Current from there', <code>{compare.current_hex || '–'}</code>],
            ]}
          />
        </Panel>
      )}
    </>
  )
}
