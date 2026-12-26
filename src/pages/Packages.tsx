import { save } from '../platform'
import { useState } from 'react'
import { api, type Package } from '../api'
import { Badge, Button, bytes, CleanupButton, Empty, Facts, Loading, Panel, reveal, useAction, useLoad, useQueue, useShell, when } from '../ui'

export default function Packages() {
  const packages = useLoad(api.packages, [])
  const [open, setOpen] = useState<number>()
  if (!packages.data) return <Loading error={packages.error} loading={packages.loading} />
  if (!packages.data.length) return <Empty>No verified packages yet. Packages that fail verification are not listed here.</Empty>
  const chosen = packages.data.find((p) => p.id === open)
  return (
    <div className="space-y-4">
      <Panel title="Packages">
        <table>
          <thead><tr><th>Game</th><th>File</th><th>Size</th><th>Built</th><th>Console</th><th></th></tr></thead>
          <tbody>
            {packages.data.map((p) => (
              <tr key={p.id}>
                <td>{p.key}</td>
                <td className="break-all">{p.path}{!p.exists && <div><Badge value="failed" label="File missing" /></div>}</td>
                <td>{bytes(p.size)}</td><td>{when(p.built_at)}</td><td><Badge value={p.console_status} /></td>
                <td><Button onClick={() => setOpen(p.id)}>Details</Button></td>
              </tr>
            ))}
          </tbody>
        </table>
      </Panel>
      {chosen && <Details key={chosen.id} pkg={chosen} onClose={() => setOpen(undefined)} />}
    </div>
  )
}

function Details({ pkg, onClose }: { pkg: Package; onClose: () => void }) {
  const { go, games, notify } = useShell()
  const act = useAction()
  const queue = useQueue()
  const [passcode, setPasscode] = useState('')
  const [note, setNote] = useState(pkg.console_note)
  const [status, setStatus] = useState<string>(pkg.console_status)
  const [inspection, setInspection] = useState<unknown>()
  const inLibrary = games.some((g) => g.id === pkg.game_id)
  return (
    <Panel title="Package details" actions={<Button onClick={onClose}>Close</Button>}>
      <div className="space-y-4">
        <Facts items={[['File', pkg.path], ['Size', `${bytes(pkg.size)} (${pkg.size} bytes)`], ['SHA-256', pkg.sha256], ['Built', when(pkg.built_at)]]} />
        <div className="flex flex-wrap gap-2">
          <Button disabled={!pkg.exists} onClick={() => reveal(pkg.path)}>Open output folder</Button>
          <Button disabled={!inLibrary} onClick={() => go('builder', pkg.game_id)}>Rebuild…</Button>
          <Button disabled={!pkg.exists} onClick={() => api.inspectPackage(pkg.id).then(setInspection, (e) => notify(String(e), 'bad'))}>Read package header</Button>
          <Button
            onClick={async () => {
              const destination = await save({ title: 'Export build report', defaultPath: `${pkg.key}-build-report.json` })
              if (destination) act(() => api.exportReport(pkg.id, destination), 'Report exported')
            }}
          >
            Export build report…
          </Button>
          <CleanupButton gameId={pkg.game_id} ready={pkg.exists && inLibrary} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <input type="password" autoComplete="off" aria-label="Passcode" placeholder="Passcode (default zeros)" value={passcode} onChange={(e) => setPasscode(e.target.value)} />
          <Button disabled={!pkg.exists || !inLibrary} onClick={() => queue([pkg.game_id], { kind: 'verify_package', package_id: pkg.id, passcode })}>
            Verify hash and structure
          </Button>
        </div>
        <form
          className="flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            act(() => api.setConsoleResult(pkg.id, status, note), 'Console result saved')
          }}
        >
          <span className="text-muted">Your console result</span>
          <select aria-label="Console result" value={status} onChange={(e) => setStatus(e.target.value)}>
            <option value="not_tested">Not tested</option>
            <option value="works">Works (I tested it)</option>
            <option value="fails">Fails (I tested it)</option>
          </select>
          <input className="w-96" aria-label="Note" placeholder="Console model, firmware, what you saw" value={note} onChange={(e) => setNote(e.target.value)} />
          <Button type="submit">Save</Button>
        </form>
        {inspection !== undefined && <Json title="Package header" value={inspection} />}
        <Json title="Build report" value={pkg.report} />
      </div>
    </Panel>
  )
}

function Json({ title, value }: { title: string; value: unknown }) {
  return (
    <details>
      <summary className="cursor-pointer">{title}</summary>
      <pre className="mt-2 max-h-96 overflow-auto rounded-md bg-canvas p-3 text-xs">{JSON.stringify(value, null, 2)}</pre>
    </details>
  )
}
