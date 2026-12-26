import { useState } from 'react'
import { api, type Game, type WorkspaceView } from '../api'
import { Badge, Button, bytes, CleanupButton, ConvertButton, Empty, Facts, ForGame, GameIcon, Loading, Notice, OneClickButton, Panel, reveal, useAction, useLoad, useShell, when, words } from '../ui'
import { BackupTable } from './Backups'
import { StatusBadges } from './Library'
import { LogTable } from './Logs'
import { ChangeList } from './Modifications'
import { ReportList } from './Backport'

const TABS = ['Overview', 'Original files', 'Backups', 'Backport history', 'Modified files', 'Restore history', 'Packages', 'Logs']

export default function GameDetails() {
  return <ForGame>{(game) => <Details game={game} />}</ForGame>
}

function Details({ game }: { game: Game }) {
  const { go } = useShell()
  const act = useAction()
  const [tab, setTab] = useState(TABS[0])
  const view = useLoad(() => api.workspace(game.id), [game.id])
  const info = game.info
  return (
    <>
      <Panel>
        <div className="flex gap-4">
          <GameIcon game={game} size={112} />
          <div className="min-w-0 flex-1 space-y-2">
            <h2 className="text-xl font-semibold">{info.title}</h2>
            <StatusBadges game={game} />
            <div className="flex flex-wrap gap-2 pt-1">
              <ConvertButton gameIds={[game.id]} go={() => go('queue')} />
              <OneClickButton gameId={game.id} go={() => go('queue')} />
              <Button onClick={() => go('backport')}>Backport</Button>
              <Button onClick={() => go('builder')}>Build FPKG</Button>
              <Button onClick={() => go('backups')}>Backups</Button>
              <Button onClick={() => go('restore')}>Restore</Button>
              <Button onClick={() => act(() => api.rescan(game.id), 'Rescanned')}>Rescan</Button>
              <CleanupButton gameId={game.id} ready={game.status.package === 'verified'} />
            </div>
          </div>
        </div>
      </Panel>
      {game.status.needs_recovery && (
        <Notice tone="bad">
          An earlier operation did not finish. Open the{' '}
          <button className="underline" onClick={() => go(game.status.backup === 'interrupted' ? 'backups' : 'restore')}>
            {game.status.backup === 'interrupted' ? 'Backup Manager' : 'Restore Manager'}
          </button>.
        </Notice>
      )}
      <div role="tablist" className="flex flex-wrap gap-1 border-b border-line">
        {TABS.map((t) => (
          <button key={t} role="tab" aria-selected={tab === t} onClick={() => setTab(t)} className={`border-b-2 px-3 py-1.5 ${tab === t ? 'border-accent-soft text-ink' : 'border-transparent text-muted'}`}>
            {t}
          </button>
        ))}
      </div>
      {!view.data ? <Loading error={view.error} loading={view.loading} /> : <Tab tab={tab} game={game} view={view.data} />}
    </>
  )
}

function Tab({ tab, game, view }: { tab: string; game: Game; view: WorkspaceView }) {
  const info = game.info
  if (tab === 'Overview')
    return (
      <>
        {!info.measured && <Notice>Quick scan: the size, file count and full module list are not read yet. Press Rescan to read them (slow on a network share). Backport and Build read what they need themselves.</Notice>}
        {info.warnings.map((w) => <Notice key={w}>{w}</Notice>)}
        <Panel title="Game information">
          <Facts
            items={[
              ['Title ID', info.title_id],
              ['Content ID', info.content_id],
              ['Version', info.version],
              ['SDK (eboot.bin)', info.sdk_major],
              ['SDK (param.json)', info.param_sdk],
              ['Required firmware', info.required_firmware ?? 'Not reliably stated'],
              ['Metadata', [info.has_param_json && 'param.json', info.has_param_sfo && 'param.sfo'].filter(Boolean).join(', ') || 'none'],
              ['Folder size', info.measured ? bytes(info.size) : 'Not measured yet'],
              ['Files', info.measured ? info.file_count : 'Not measured yet'],
              ['Scanned', when(game.scanned_at)],
            ]}
          />
        </Panel>
        <Panel title="Executables">
          {!info.executables.length ? <Empty>No executable files found.</Empty> : (
            <table>
              <thead><tr><th>File</th><th>Type</th><th>SDK</th><th>Size</th><th>Note</th></tr></thead>
              <tbody>
                {info.executables.map((m) => (
                  <tr key={m.path}>
                    <td className="break-all">{m.path}</td>
                    <td><Badge value={m.kind === 'protected_self' ? 'blocked' : m.kind} label={words(m.kind)} /></td>
                    <td>{m.sdk_major ?? '–'}</td>
                    <td>{bytes(m.size)}</td>
                    <td className="text-muted">{m.note}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Panel>
      </>
    )
  if (tab === 'Original files')
    return (
      <Panel title="Original game folder" actions={<Button onClick={() => reveal(info.path)}>Show in file manager</Button>}>
        <Facts items={[['Path', info.path], ['Handling', view.root.startsWith(info.path) ? 'Game files are not changed. The only addition is the work folder below.' : 'Not changed. Work is kept elsewhere.'], ['Work folder', view.root]]} />
      </Panel>
    )
  if (tab === 'Backups') return <BackupTable game={game} view={view} />
  if (tab === 'Backport history') return <ReportList reports={view.reports} />
  if (tab === 'Modified files') return view.working ? <ChangeList game={game} /> : <Empty>There is no working copy yet.</Empty>
  if (tab === 'Restore history') {
    const restores = view.working?.operations.filter((o) => o.operation.startsWith('restore')) ?? []
    return (
      <Panel>
        {!restores.length ? <Empty>Nothing has been restored.</Empty> : (
          <table>
            <thead><tr><th>When</th><th>Operation</th><th>Status</th><th>Files</th></tr></thead>
            <tbody>
              {restores.map((o) => (
                <tr key={o.id}>
                  <td>{when(o.started_at)}</td><td>{words(o.operation)}</td><td><Badge value={o.status} /></td>
                  <td className="break-all">{o.files_modified.map((f) => f.path).join(', ')}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    )
  }
  if (tab === 'Packages')
    return (
      <Panel>
        {!view.packages.length ? <Empty>No packages built.</Empty> : (
          <table>
            <thead><tr><th>Package</th><th>Size</th><th>Built</th><th></th></tr></thead>
            <tbody>
              {view.packages.map((p) => (
                <tr key={p.id}>
                  <td className="break-all">{p.path}{!p.exists && <Badge value="failed" label="File missing" />}</td>
                  <td>{bytes(p.size)}</td><td>{when(p.built_at)}</td>
                  <td><Button disabled={!p.exists} onClick={() => reveal(p.path)}>Show</Button></td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    )
  return <LogTable titleId={game.key} />
}
