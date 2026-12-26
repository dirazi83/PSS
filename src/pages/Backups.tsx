import { api, type Game, type WorkspaceView } from '../api'
import { Badge, Button, bytes, confirmAction, Empty, ForGame, Loading, Notice, Panel, pickFolder, reveal, useLoad, useQueue, when } from '../ui'

export default function Backups() {
  return <ForGame>{(game) => <Manager game={game} />}</ForGame>
}

function Manager({ game }: { game: Game }) {
  const view = useLoad(() => api.workspace(game.id), [game.id])
  return view.data ? <BackupTable game={game} view={view.data} /> : <Loading error={view.error} loading={view.loading} />
}

export function BackupTable({ game, view }: { game: Game; view: WorkspaceView }) {
  const queue = useQueue()
  return (
    <>
      {view.partials.map((p) => (
        <Notice key={p.name}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span>Unfinished backup {p.name.replace('.partial-', '')}, started {when(p.started_at)}. It is not usable until it completes.</span>
            <span className="flex gap-2">
              {p.source_path === game.info.path && <Button onClick={() => queue([game.id], { kind: 'backup' })}>Resume</Button>}
              <Button
                tone="danger"
                onClick={async () => {
                  if (await confirmAction('Delete this unfinished copy? The game folder and finished backups are not affected.', 'Discard unfinished backup'))
                    queue([game.id], { kind: 'discard_partial', name: p.name })
                }}
              >
                Discard
              </Button>
            </span>
          </div>
        </Notice>
      ))}
      <Panel title="Original backups" actions={<Button tone="primary" onClick={() => queue([game.id], { kind: 'backup' })}>Create new backup</Button>}>
        {!view.backups.length ? <Empty>No backup yet. A backup is made automatically before the first change.</Empty> : (
          <table>
            <thead><tr><th>Backup</th><th>Created</th><th>Game version</th><th>Files</th><th>Size</th><th>Status</th><th></th></tr></thead>
            <tbody>
              {view.backups.map((b) => (
                <tr key={b.backup_id}>
                  <td>{b.backup_id}{view.working?.backup_id === b.backup_id && <div className="text-xs text-muted">working copy base</div>}</td>
                  <td>{when(b.created_at)}</td><td>{b.game_version ?? '–'}</td><td>{b.files}</td><td>{bytes(b.total_bytes)}</td>
                  <td>
                    <Badge value={b.verified ? 'verified' : 'failed'} label={b.verified ? 'Verified' : 'Not verified'} />
                    {b.error && <div className="text-xs text-bad">{b.error}</div>}
                    {b.source_path !== game.info.path && <div className="text-xs text-muted" title={b.source_path}>from another folder</div>}
                  </td>
                  <td>
                    <div className="flex flex-wrap justify-end gap-1">
                      <Button onClick={() => queue([game.id], { kind: 'verify_backup', backup_id: b.backup_id })}>Verify</Button>
                      <Button onClick={() => reveal(`${view.root}/Original/${b.backup_id}/backup-manifest.json`)}>Browse</Button>
                      <Button
                        disabled={!b.verified}
                        onClick={async () => {
                          if (!view.working) return queue([game.id], { kind: 'create_working', backup_id: b.backup_id })
                          if (await confirmAction(`Start a new working copy from ${b.backup_id}? The current one is moved to Snapshots, not deleted.`, 'Reset working copy'))
                            queue([game.id], { kind: 'reset_working', backup_id: b.backup_id })
                        }}
                      >
                        {view.working ? 'Reset working copy' : 'Make working copy'}
                      </Button>
                      <Button
                        disabled={!b.verified}
                        onClick={async () => {
                          const destination = await pickFolder('Choose an empty folder for the original files')
                          if (destination) queue([game.id], { kind: 'export_original', backup_id: b.backup_id, destination })
                        }}
                      >
                        Export…
                      </Button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <p className="mt-3 text-xs text-muted">Stored in: {view.root}. Backups are never overwritten. Only “Delete all but PKG”, which you start yourself, removes them.</p>
      </Panel>
    </>
  )
}
