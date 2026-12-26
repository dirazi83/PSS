import { useEffect, useState } from 'react'
import { api, type BackportReport, type Game, type Plan } from '../api'
import { Badge, Button, confirmAction, Empty, ForGame, Loading, Notice, Panel, pickFolder, reveal, useLoad, useQueue, useShell, when, words } from '../ui'

export default function Backport() {
  return <ForGame>{(game) => <Setup game={game} />}</ForGame>
}

function Setup({ game }: { game: Game }) {
  const { tick, go } = useShell()
  const queue = useQueue()
  const [target, setTarget] = useState(4)
  const [fakelib, setFakelib] = useState<string | null>(null)
  const [fakeSign, setFakeSign] = useState(false)
  const [allowBlocked, setAllowBlocked] = useState(false)
  const [result, setResult] = useState<{ from: string; plan: Plan }>()
  const [error, setError] = useState('')
  const view = useLoad(() => api.workspace(game.id), [game.id])
  // Only the library helper can fake-sign.
  const engine = useLoad(() => api.engineStatus('library'), [])

  useEffect(() => {
    let current = true
    setResult(undefined)
    api.backportPlan(game.id, target).then(
      (value) => current && (setResult(value), setError('')),
      (reason) => current && setError(String(reason)),
    )
    return () => {
      current = false
    }
  }, [game.id, target, tick])

  const plan = result?.plan
  const unresolved = view.data?.working?.unresolved
  const blocked = !plan || plan.errors.length > 0 || (plan.blocked > 0 && !allowBlocked) || Boolean(unresolved)

  const start = async () => {
    const message = `Backport ${game.info.title} to SDK ${target}?\n\nA backup is verified (or created) first, and only the working copy is changed. This does not show that the game will run on a console.`
    if (await confirmAction(message, 'Start backport'))
      await queue([game.id], { kind: 'backport', options: { target_sdk: target, fakelib, fake_sign: fakeSign, allow_blocked: allowBlocked } })
  }

  return (
    <>
      {unresolved && (
        <Notice tone="bad">
          Operation “{words(unresolved.operation)}” did not finish. <button className="underline" onClick={() => go('restore')}>Recover it</button> first.
        </Notice>
      )}
      <Panel title="Options" actions={<Button tone="primary" disabled={blocked} onClick={start}>Start backport</Button>}>
        <div className="grid gap-3">
          <label className="flex flex-wrap items-center gap-3">
            <span className="w-32 text-muted">Original SDK</span>
            <strong>{game.info.sdk_major ?? 'unknown'}</strong>
            {view.data?.working && plan?.original_sdk != null && <span className="text-muted">Working copy now: SDK {plan.original_sdk}</span>}
          </label>
          <label className="flex flex-wrap items-center gap-3">
            <span className="w-32 text-muted">Target SDK</span>
            <select value={target} onChange={(e) => setTarget(Number(e.target.value))}>
              {[1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((n) => (
                <option key={n} value={n}>SDK {n}{n === 4 ? ' (usual FW 4.xx baseline)' : ' (experimental)'}</option>
              ))}
            </select>
            <span className="text-xs text-muted">No target has been console tested by this application.</span>
          </label>
          <div className="flex flex-wrap items-center gap-3">
            <span className="w-32 text-muted">Fakelib folder</span>
            <span className="min-w-0 break-all">{fakelib ?? 'None'}</span>
            <Button onClick={async () => { const dir = await pickFolder('Folder with your replacement libraries'); if (dir) setFakelib(dir) }}>Choose…</Button>
            {fakelib && <Button onClick={() => setFakelib(null)}>Clear</Button>}
            <span className="text-xs text-muted">Optional. You supply the libraries; none are included.</span>
          </div>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={fakeSign} disabled={!engine.data?.available} onChange={(e) => setFakeSign(e.target.checked)} />
            Fake-sign raw ELF files after patching {engine.data && !engine.data.available && <span className="text-muted">(needs the LibProsperoPkg helper)</span>}
          </label>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={allowBlocked} onChange={(e) => setAllowBlocked(e.target.checked)} />
            Continue when some modules cannot be modified (the result is marked partial)
          </label>
        </div>
      </Panel>
      <Panel title={result ? `Plan from the ${result.from}` : 'Plan'}>
        {!plan ? <Loading error={error} loading={!error} /> : (
          <div className="space-y-3">
            {plan.errors.map((e) => <Notice key={e} tone="bad">{e}</Notice>)}
            <p className="text-muted">
              {plan.patchable + (plan.param_json.length ? 1 : 0)} file(s) would change, {plan.blocked} blocked.
            </p>
            {plan.patchable === 0 && plan.errors.length === 0 && (
              <Notice tone="info">The executables are already low enough. Only param.json will be changed.</Notice>
            )}
            {plan.param_json.length > 0 && (
              <div>
                <h3 className="text-muted">sce_sys/param.json</h3>
                <ul className="font-mono text-xs">{plan.param_json.map((line) => <li key={line}>{line}</li>)}</ul>
              </div>
            )}
            {!plan.items.length ? <Empty>No executable files.</Empty> : (
              <table>
                <thead><tr><th>File</th><th>Type</th><th>SDK</th><th>Action</th><th>Note</th></tr></thead>
                <tbody>
                  {plan.items.map((i) => (
                    <tr key={i.path}>
                      <td className="break-all">{i.path}</td><td>{words(i.kind)}</td><td>{i.sdk_major ?? '–'}</td>
                      <td><Badge value={i.action} /></td><td className="text-muted">{i.note}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        )}
      </Panel>
      <ReportList reports={view.data?.reports ?? []} />
    </>
  )
}

export function ReportList({ reports }: { reports: BackportReport[] }) {
  return (
    <Panel title="Backport reports">
      {!reports.length ? <Empty>No backport has been run.</Empty> : reports.map((r) => (
        <details key={r.operation_id} className="border-b border-line py-2">
          <summary className="cursor-pointer">
            {when(r.created_at)} · SDK {r.target_sdk} <Badge value={r.status} /> <span className="text-muted">Console: not tested</span>
          </summary>
          <div className="space-y-2 pt-2">
            <Button onClick={() => reveal(`${r.folder}/backport-report.json`)}>Show report and ZIP</Button>
            <table>
              <thead><tr><th>File</th><th>Action</th><th>SDK</th><th>Note</th></tr></thead>
              <tbody>
                {r.items.map((i) => (
                  <tr key={i.path}>
                    <td className="break-all">{i.path}</td><td><Badge value={i.action} /></td>
                    <td>{i.old_sdk ?? '–'} → {i.new_sdk ?? '–'}</td><td className="text-muted">{i.note}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            {[...r.param_json, ...r.fakelib_files.map((f) => `added ${f}`)].map((line) => <div key={line} className="text-muted">{line}</div>)}
          </div>
        </details>
      ))}
    </Panel>
  )
}
