import { open } from '../platform'
import { useEffect, useState } from 'react'
import { api, ENGINE_NAMES, type EngineKind, type Settings as Values } from '../api'
import { Button, confirmAction, Facts, Loading, Notice, Panel, pickFolder, reveal, useAction, useLoad } from '../ui'

export default function Settings() {
  const act = useAction()
  const [values, setValues] = useState<Values>()
  useEffect(() => void act(async () => setValues(await api.getSettings())), [])
  if (!values) return <Loading error="" loading />
  const set = (change: Partial<Values>) => setValues({ ...values, ...change })
  return (
    <div className="space-y-4">
      <Panel title="Settings" actions={
        <>
          <Button
            tone="danger"
            onClick={async () => {
              if (await confirmAction('Reset every setting to its default, including the engine paths? Games, backups and packages are not touched.', 'Reset settings'))
                act(async () => {
                  await api.resetSettings()
                  setValues(await api.getSettings())
                }, 'Settings reset')
            }}
          >
            Reset all settings
          </Button>
          <Button tone="primary" onClick={() => act(() => api.saveSettings(values), 'Settings saved')}>Save</Button>
        </>
      }>
        <div className="grid gap-4">
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={values.work_in_game_folder} onChange={(e) => set({ work_in_game_folder: e.target.checked })} />
            Keep each game's backups, working copy and packages inside its own folder, in <code>_PS5PKG</code>
          </label>
          <p className="text-xs text-muted">
            Game files are not changed. The folder grows to several times the game's size, and copying the game folder to a console
            copies it too.
          </p>
          <div className="flex flex-wrap items-center gap-3">
            <span className="w-40 text-muted">Library folder</span>
            <input className="min-w-96 flex-1" aria-label="Library folder" disabled={values.work_in_game_folder} value={values.library_dir} onChange={(e) => set({ library_dir: e.target.value })} />
            <Button disabled={values.work_in_game_folder} onClick={async () => { const dir = await pickFolder('Library folder'); if (dir) set({ library_dir: dir }) }}>Choose…</Button>
          </div>
          <p className="text-xs text-muted">Changing where work is kept does not move what already exists.</p>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={values.new_backup_each_backport} onChange={(e) => set({ new_backup_each_backport: e.target.checked })} />
            Make a new backup before every backport (otherwise reuse a verified one)
          </label>
          <label className="flex items-center gap-3">
            <span className="w-40 text-muted">Parallel jobs</span>
            <input type="number" min={1} max={4} value={values.parallel_jobs} onChange={(e) => set({ parallel_jobs: Number(e.target.value) })} />
            <span className="text-xs text-muted">Jobs for the same game never run together.</span>
          </label>
          <label className="flex items-center gap-3">
            <span className="w-40 text-muted">Scan depth</span>
            <input type="number" min={1} max={12} value={values.scan_depth} onChange={(e) => set({ scan_depth: Number(e.target.value) })} />
          </label>
          <label className="flex flex-wrap items-center gap-3">
            <span className="w-40 text-muted">Default build engine</span>
            <select value={values.packaging_engine} onChange={(e) => set({ packaging_engine: e.target.value as EngineKind })}>
              {Object.entries(ENGINE_NAMES).map(([kind, name]) => (
                <option key={kind} value={kind}>{name}</option>
              ))}
            </select>
          </label>
          <div className="flex flex-wrap items-center gap-3">
            <span className="w-40 text-muted">Library helper</span>
            <input className="min-w-96 flex-1" aria-label="Library helper path" placeholder="Found automatically" value={values.engine_path} onChange={(e) => set({ engine_path: e.target.value })} />
            <Button onClick={async () => { const file = await open({ title: 'ps5pkg-engine.dll' }); if (typeof file === 'string') set({ engine_path: file }) }}>Choose…</Button>
          </div>
          <div className="flex flex-wrap items-center gap-3">
            <span className="w-40 text-muted">fpkg-cli</span>
            <input className="min-w-96 flex-1" aria-label="fpkg-cli path" placeholder="The fpkg-cli file you installed" value={values.fpkg_cli_path} onChange={(e) => set({ fpkg_cli_path: e.target.value })} />
            <Button onClick={async () => { const file = await open({ title: 'fpkg-cli' }); if (typeof file === 'string') set({ fpkg_cli_path: file }) }}>Choose…</Button>
          </div>
          <p className="text-xs text-muted">
            fpkg-cli comes from PSVIETHOA FPKG Builder, which you download and install yourself. It is always run with the Sony SDK
            turned off. Fake signing still needs the library helper.
          </p>
        </div>
      </Panel>
      {(['library', 'fpkg_cli'] as const).map((kind) => (
        <EngineStatusPanel key={kind} kind={kind} />
      ))}
    </div>
  )
}

/** Status of one engine as saved, not as typed above. */
function EngineStatusPanel({ kind }: { kind: EngineKind }) {
  const engine = useLoad(() => api.engineStatus(kind), [kind])
  const info = engine.data?.info
  return (
    <Panel title={`Status: ${ENGINE_NAMES[kind]}`}>
      {!engine.data ? <Loading error={engine.error} loading={engine.loading} /> : engine.data.available ? (
        <Facts
          items={[
            ['Engine', `${info?.engine} ${info?.version ?? ''}`],
            ...(info?.commit ? ([['Commit', info.commit], ['SHA3-256', info.sha3], ['Runtime', info.runtime]] as [string, string | undefined][]) : []),
            ['Path', engine.data.path],
          ]}
        />
      ) : (
        <Notice tone="info">{engine.data.error}</Notice>
      )}
    </Panel>
  )
}

export function About() {
  const about = useLoad(api.about, [])
  if (!about.data) return <Loading error={about.error} loading={about.loading} />
  const a = about.data
  return (
    <div className="space-y-4">
      <Panel title="PS5 Backport & FPKG Builder" actions={<Button onClick={() => reveal(a.data_dir)}>Show data folder</Button>}>
        <Facts items={[['Version', a.version], ['System', `${a.os} ${a.arch}`], ['Data folder', a.data_dir]]} />
      </Panel>
      <Panel title="What this tool does not tell you">
        <ul className="list-disc space-y-1 pl-5">
          <li>A finished backport or package has not been tested on a console unless you record that yourself.</li>
          <li>It does not decrypt games and includes no Sony software or libraries.</li>
          <li>{a.engine_limitation}.</li>
        </ul>
      </Panel>
      <Panel title="Credits">
        <p>Package engine: LibProsperoPkg by SvenGDK (GPL-3.0). SDK patching approach published by idlesauce. Workflow ideas from PS5 Backport GUI (Deckerr97) and PSVIETHOA FPKG Builder; no code from either is included.</p>
        <p className="mt-2 text-muted">Use it only with games and consoles you are entitled to use.</p>
      </Panel>
    </div>
  )
}
