import { SegmentedControl } from 'open-glass-ui'
import { api, type Game, type WorkspaceView } from '../api'
import { Badge, Button, bytes, CleanupButton, Empty, Facts, GameIcon, Loading, Notice, Panel, reveal, useAction, useLoad, when, words } from '../ui'
import Backport from './Backport'
import Backups from './Backups'
import Builder from './Builder'
import { StatusBadges } from './Games'
import { LogTable } from './Logs'
import Modifications from './Modifications'
import Packages from './Packages'
import Restore from './Restore'

const TOOLS = ['Overview', 'Backport', 'Build', 'Packages', 'Backups', 'Changes', 'Restore', 'Log'] as const
export type Tool = (typeof TOOLS)[number]
export interface ToolProps {
  game: Game
  view: WorkspaceView
  show: (tool: Tool) => void
}

/** Everything that can be done with one game, in place of the list. */
export default function GameTools({ game, tool, show, onClose }: { game: Game; tool: Tool; show: (tool: Tool) => void; onClose: () => void }) {
  const act = useAction()
  const view = useLoad(() => api.workspace(game.id), [game.id])
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <Button onClick={onClose}>‹ All games</Button>
        <GameIcon game={game} size={40} />
        <div className="min-w-0 flex-1">
          <h2 className="truncate font-semibold">{game.info.title}</h2>
          <StatusBadges game={game} />
        </div>
        <Button onClick={() => act(() => api.rescan(game.id), 'Rescanned')}>Full rescan</Button>
        <CleanupButton gameId={game.id} ready={game.status.package === 'verified'} />
      </div>
      <SegmentedControl aria-label="Tool" value={tool} onValueChange={show} items={TOOLS.map((value) => ({ value, label: value }))} />
      {game.status.needs_recovery && (
        <Notice tone="bad">
          An earlier operation did not finish. Open{' '}
          <button className="underline" onClick={() => show(game.status.backup === 'interrupted' ? 'Backups' : 'Restore')}>
            {game.status.backup === 'interrupted' ? 'Backups' : 'Restore'}
          </button>.
        </Notice>
      )}
      {!view.data ? <Loading error={view.error} loading={view.loading} /> : <Current tool={tool} game={game} view={view.data} show={show} />}
    </div>
  )
}

function Current({ tool, ...props }: ToolProps & { tool: Tool }) {
  if (tool === 'Backport') return <Backport {...props} />
  if (tool === 'Build') return <Builder {...props} />
  if (tool === 'Packages') return <Packages {...props} />
  if (tool === 'Backups') return <Backups {...props} />
  if (tool === 'Changes') return <Modifications {...props} />
  if (tool === 'Restore') return <Restore {...props} />
  if (tool === 'Log') return <LogTable titleId={props.game.key} />
  return <Overview {...props} />
}

function Overview({ game, view }: ToolProps) {
  const info = game.info
  return (
    <>
      {!info.measured && <Notice>Quick scan: the size, file count and full module list are not read yet. Press Full rescan to read them (slow on a network share). Backport and Build read what they need themselves.</Notice>}
      {info.warnings.map((w) => <Notice key={w}>{w}</Notice>)}
      <Panel title="Game information" actions={<Button onClick={() => reveal(info.path)}>Show folder</Button>}>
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
            ['Game folder', info.path],
            ['Work folder', view.root],
            ['Handling', view.root.startsWith(info.path) ? 'Game files are not changed. The only addition is the work folder.' : 'Not changed. Work is kept elsewhere.'],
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
}
