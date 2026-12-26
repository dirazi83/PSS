import { useState } from 'react'
import { api, type Game, type Restore as Mode } from '../api'
import { Button, confirmAction, Empty, ForGame, Loading, Notice, Panel, useLoad, useQueue, useShell, when, words } from '../ui'

export default function Restore() {
  return <ForGame>{(game) => <Manager game={game} />}</ForGame>
}

/** Shows exactly what a restore would do, then asks for confirmation. */
export function PreviewPanel({ game, restore, onClose }: { game: Game; restore: Mode; onClose: () => void }) {
  const queue = useQueue()
  const preview = useLoad(() => api.restorePreview(game.id, restore), [game.id, restore])
  const p = preview.data
  const groups: [string, string[]][] = p
    ? [['Replace with the stored version', p.replace], ['Recreate (currently missing)', p.recreate], ['Remove from the working copy', p.remove], ['Changed outside the app', p.unexpected]]
    : []
  const count = p ? p.replace.length + p.recreate.length + p.remove.length : 0
  return (
    <Panel
      title="Restore preview"
      actions={
        <>
          <Button onClick={onClose}>Close</Button>
          <Button
            tone="primary"
            disabled={!count}
            onClick={async () => {
              if (await confirmAction(`Restore ${count} file(s)? The backup is verified first and the current state is saved as a snapshot.`, 'Confirm restore')) {
                await queue([game.id], { kind: 'restore', restore })
                onClose()
              }
            }}
          >
            Restore {count || ''} file(s)
          </Button>
        </>
      }
    >
      {!p ? <Loading error={preview.error} loading={preview.loading} /> : !count ? <Empty>Nothing to restore: the files already match.</Empty> : (
        <div className="space-y-3">
          {groups.filter(([, files]) => files.length).map(([label, files]) => (
            <div key={label}>
              <h3 className={label.startsWith('Changed') ? 'text-warn' : 'text-muted'}>{label} ({files.length})</h3>
              <ul className="max-h-40 overflow-auto font-mono text-xs">{files.map((f) => <li key={f}>{f}</li>)}</ul>
            </div>
          ))}
        </div>
      )}
    </Panel>
  )
}

function Manager({ game }: { game: Game }) {
  const { go } = useShell()
  const queue = useQueue()
  const view = useLoad(() => api.workspace(game.id), [game.id])
  const [mode, setMode] = useState<Mode>()
  if (!view.data) return <Loading error={view.error} loading={view.loading} />
  const working = view.data.working
  if (!working) return <Empty>{view.data.working_error ?? 'There is no working copy, so there is nothing to restore. The original folder is never changed.'}</Empty>
  return (
    <>
      {working.unresolved && (
        <Notice tone="bad">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span>“{words(working.unresolved.operation)}” started {when(working.unresolved.started_at)} did not finish. {working.unresolved.error}</span>
            <Button
              tone="primary"
              onClick={async () => {
                if (await confirmAction('Return the working copy to its state before that operation?', 'Recover')) queue([game.id], { kind: 'recover' })
              }}
            >
              Recover
            </Button>
          </div>
        </Notice>
      )}
      <div className="grid gap-4 lg:grid-cols-2">
        <Panel title="Restore everything">
          <p className="mb-3 text-muted">Return the whole working copy to the verified backup {working.backup_id}. Added files are removed and kept in a snapshot.</p>
          <Button onClick={() => setMode({ mode: 'all' })}>Preview full restore</Button>
        </Panel>
        <Panel title="Restore selected files">
          <p className="mb-3 text-muted">Pick one or more modified files and restore only those.</p>
          <Button onClick={() => go('modifications')}>Choose files</Button>
        </Panel>
      </div>
      {mode && <PreviewPanel key={JSON.stringify(mode)} game={game} restore={mode} onClose={() => setMode(undefined)} />}
      <Panel title="Restore a previous working version">
        {!view.data.snapshots.length ? <Empty>No snapshots yet. One is saved before every operation.</Empty> : (
          <table>
            <thead><tr><th>Saved</th><th>Label</th><th>Backup</th><th>State</th><th></th></tr></thead>
            <tbody>
              {view.data.snapshots.map((s) => (
                <tr key={s.id}>
                  <td>{when(s.created_at)}</td><td>{words(s.label)}</td><td>{s.backup_id}</td>
                  <td>{s.files.length} changed, {s.removed.length} removed{s.backport ? ` · SDK ${s.backport.target_sdk}` : ''}</td>
                  <td>
                    <Button disabled={s.backup_id !== working.backup_id} onClick={() => setMode({ mode: 'snapshot', snapshot_id: s.id })}>
                      Preview
                    </Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </>
  )
}
