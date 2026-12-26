import { api } from '../api'
import { Badge, Button, Empty, Loading, Notice, Panel, useLoad, useShell, when, words } from '../ui'

export default function Dashboard() {
  const { go, addFolders } = useShell()
  const { data, error, loading } = useLoad(api.dashboard, [])
  const engine = useLoad(() => api.engineStatus(), [])
  if (!data) return <Loading error={error} loading={loading} />
  const tiles: [string, number][] = [
    ['Games in library', data.games],
    ['With verified backup', data.backed_up],
    ['Backported', data.backported],
    ['Ready for packaging', data.ready],
    ['Verified packages', data.packages],
    ['Failed operations', data.failed],
  ]
  return (
    <div className="space-y-4">
      {(data.needs_recovery > 0 || data.interrupted_jobs > 0) && (
        <Notice>
          {data.needs_recovery > 0 && <span>{data.needs_recovery} game(s) have an unfinished operation. </span>}
          {data.interrupted_jobs > 0 && <span>{data.interrupted_jobs} job(s) were interrupted. </span>}
          <button className="underline" onClick={() => go(data.needs_recovery ? 'library' : 'queue')}>Review</button>
        </Notice>
      )}
      {engine.data && !engine.data.available && (
        <Notice tone="info">
          Packaging is unavailable: {engine.data.error} Backup, backport and restore work without it.
        </Notice>
      )}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-3">
        {tiles.map(([label, value]) => (
          <div key={label} className="rounded-lg border border-line bg-panel p-4">
            <div className="text-3xl font-semibold tabular-nums">{value}</div>
            <div className="text-muted">{label}</div>
          </div>
        ))}
      </div>
      <Panel title="Recent activity">
        {data.recent.length === 0 ? (
          <Empty>
            Nothing yet. <Button tone="primary" onClick={addFolders}>Add game folder</Button> or drop one on this window.
          </Empty>
        ) : (
          <table>
            <thead>
              <tr><th>Job</th><th>Game</th><th>Operation</th><th>Status</th><th>Created</th></tr>
            </thead>
            <tbody>
              {data.recent.map((job) => (
                <tr key={job.id}>
                  <td>{job.id}</td>
                  <td>{job.key}</td>
                  <td>{words(job.kind)}</td>
                  <td><Badge value={job.status} />{job.error && <div className="text-xs text-bad">{job.error}</div>}</td>
                  <td>{when(job.created_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </div>
  )
}
