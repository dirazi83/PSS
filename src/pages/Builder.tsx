import { useState } from 'react'
import { api, ENGINE_NAMES, type BuildOptions, type EngineKind, type Game } from '../api'
import { Badge, Button, bytes, confirmAction, Facts, ForGame, Loading, Notice, Panel, pickFolder, useLoad, useQueue, useShell } from '../ui'
import { LogTable } from './Logs'

export default function Builder() {
  return <ForGame>{(game) => <Form game={game} />}</ForGame>
}

function Form({ game }: { game: Game }) {
  const { go } = useShell()
  const queue = useQueue()
  const [options, setOptions] = useState<BuildOptions>({
    source: game.status.backport === 'none' ? 'original' : 'working',
    output_dir: null,
    file_name: null,
    passcode: '',
    overwrite: false,
    engine: null,
  })
  const set = (change: Partial<BuildOptions>) => setOptions((o) => ({ ...o, ...change }))
  const preflight = useLoad(() => api.preflight(game.id, options), [game.id, options])
  const settings = useLoad(api.getSettings, [])
  const selected: EngineKind = options.engine ?? settings.data?.packaging_engine ?? 'library'
  const engine = useLoad(() => api.engineStatus(selected), [selected])
  const about = useLoad(api.about, [])
  const p = preflight.data

  return (
    <>
      {about.data && selected === 'library' && (
        <Notice>{about.data.engine_limitation}. The unverified output is kept for inspection.</Notice>
      )}
      <Panel
        title="Build configuration"
        actions={
          <Button
            tone="primary"
            disabled={!p || p.problems.length > 0 || preflight.loading}
            onClick={async () => {
              if (!p?.output_exists || (await confirmAction(`Replace the existing package?\n${p.output_path}`, 'Overwrite package')))
                queue([game.id], { kind: 'build', options })
            }}
          >
            Build FPKG
          </Button>
        }
      >
        <div className="grid gap-3">
          <fieldset className="flex flex-wrap items-center gap-4">
            <legend className="float-left mr-4 w-28 text-muted">Source</legend>
            <label className="flex items-center gap-2">
              <input type="radio" name="source" checked={options.source === 'working'} onChange={() => set({ source: 'working' })} /> Working copy (backported)
            </label>
            <label className="flex items-center gap-2">
              <input type="radio" name="source" checked={options.source === 'original'} onChange={() => set({ source: 'original' })} /> Original (from verified backup)
            </label>
            <label className="flex items-center gap-2">
              <input type="radio" name="source" checked={options.source === 'dump'} onChange={() => set({ source: 'dump' })} /> Game folder as it is (no backup, no backport)
            </label>
          </fieldset>
          <div className="flex flex-wrap items-center gap-3">
            <span className="w-28 text-muted">Output folder</span>
            <span className="min-w-0 break-all">{options.output_dir ?? 'Default: the game\'s Packages folder'}</span>
            <Button onClick={async () => { const dir = await pickFolder('Output folder'); if (dir) set({ output_dir: dir }) }}>Choose…</Button>
            {options.output_dir && <Button onClick={() => set({ output_dir: null })}>Use default</Button>}
          </div>
          <label className="flex flex-wrap items-center gap-3">
            <span className="w-28 text-muted">File name</span>
            {/* Applied on leaving the field: each change re-reads the game folder. */}
            <input className="w-96" placeholder="From content ID and version" defaultValue={options.file_name ?? ''} onBlur={(e) => set({ file_name: e.target.value.trim() || null })} />
          </label>
          <label className="flex flex-wrap items-center gap-3">
            <span className="w-28 text-muted">Passcode</span>
            <input className="w-96 font-mono" type="password" autoComplete="off" maxLength={32} placeholder="32 zeros" defaultValue={options.passcode} onBlur={(e) => set({ passcode: e.target.value })} />
          </label>
          <label className="flex flex-wrap items-center gap-3">
            <span className="w-28 text-muted">Engine</span>
            <select value={selected} onChange={(e) => set({ engine: e.target.value as EngineKind })}>
              {Object.entries(ENGINE_NAMES).map(([kind, name]) => (
                <option key={kind} value={kind}>{name}</option>
              ))}
            </select>
            <span className="text-xs text-muted">
              {engine.data?.available ? `Version ${engine.data.info?.version ?? 'unknown'}` : engine.loading ? 'Checking…' : 'Not available'}
              {' · '}Sony Publishing Tools are never used.
            </span>
          </label>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={options.overwrite} onChange={(e) => set({ overwrite: e.target.checked })} />
            Allow replacing an existing package with the same name
          </label>
        </div>
      </Panel>
      <Panel title="Before you build" actions={<Button onClick={() => go('queue')}>Open queue</Button>}>
        {!p ? <Loading error={preflight.error} loading={preflight.loading} /> : (
          <div className="space-y-3">
            {preflight.error && <Notice tone="bad">{preflight.error}</Notice>}
            {p.problems.map((x) => <Notice key={x} tone="bad">{x}</Notice>)}
            {p.warnings.map((x) => <Notice key={x}>{x}</Notice>)}
            {!p.problems.length && <Badge value="verified" label="Ready to build" />}
            <Facts
              items={[
                ['Title', p.title], ['Title ID', p.title_id], ['Content ID', p.content_id], ['Game version', p.version],
                ['Source folder', p.source], ['SDK in source', p.sdk_major], ['Backport target', p.target_sdk ?? 'not backported'],
                ['Engine', p.engine ? `${ENGINE_NAMES[p.engine_kind ?? selected]} · ${p.engine}` : 'not available'], ['Output', p.output_path], ['Source size', bytes(p.size)],
              ]}
            />
          </div>
        )}
      </Panel>
      <LogTable titleId={game.key} operation="build" />
    </>
  )
}
