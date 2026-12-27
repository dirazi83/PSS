import { useEffect, useRef, useState } from 'react'
import { Button, TextField } from 'open-glass-ui'
import { open, save } from '../platform'
import { studio, type Planned } from '../studio'
import { Badge, bytes, confirmAction, Empty, Notice, Panel, pickFolder, useDrop, useScan, useShell } from '../ui'

const TOKENS = ['[TITLE]', '[TITLE_ID]', '[SIZE]', '[CATEGORY]', '[SYS_VER]', '[VER]']
const PRESETS = ['[TITLE_ID] - [TITLE]', '[TITLE] ([TITLE_ID])', '[TITLE_ID]_[TITLE]_[VER]', '[CATEGORY] - [TITLE] - [TITLE_ID]', '[TITLE] v[VER]']

export default function Renamer() {
  const { notify } = useShell()
  const [paths, setPaths] = useState<string[]>([])
  const [template, setTemplate] = useState(PRESETS[0])
  const [dashes, setDashes] = useState(false)
  const [plan, setPlan] = useState<Planned[]>([])
  const [skip, setSkip] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  const field = useRef<HTMLInputElement>(null)
  const { packages, scanning, found, scan, stop } = useScan()

  const load = (chosen: string[]) => {
    setPaths(chosen)
    setSkip(new Set())
    scan(chosen)
  }
  useDrop('renamer', load)

  useEffect(() => {
    let current = true
    // Never leave the old names on screen while the new ones are worked out.
    setPlan([])
    if (packages.length) studio.planRename(packages, template, dashes).then((p) => current && setPlan(p), (e) => notify(String(e), 'bad'))
    return () => {
      current = false
    }
  }, [packages, template, dashes, notify])

  const chosen = plan.filter((p) => p.status === 'rename' && !skip.has(p.path))
  const conflicts = plan.filter((p) => p.status === 'conflict').length

  const apply = async () => {
    if (!(await confirmAction(`Rename ${chosen.length} file(s)?\n\nThis cannot be undone from the app. Export the list first if you may need the old names.`, 'Rename packages'))) return
    setBusy(true)
    try {
      const results = await studio.applyRename(chosen.map(({ path, new_name }) => ({ path, new_name })))
      const failed = results.filter((r) => r.error)
      notify(`Renamed ${results.length - failed.length} of ${results.length} file(s)`, failed.length ? 'bad' : 'good')
      failed.slice(0, 3).forEach((r) => notify(r.error!, 'bad'))
      const moved = new Map(results.flatMap((r) => (r.new_path ? [[r.path, r.new_path] as const] : [])))
      window.dispatchEvent(new CustomEvent('pkg-renamed', { detail: moved }))
      load(paths.map((p) => moved.get(p) ?? p))
    } catch (error) {
      notify(String(error), 'bad')
    } finally {
      setBusy(false)
    }
  }

  const exportCsv = async () => {
    const destination = await save({ title: 'Export the rename list', defaultPath: 'rename_list.csv', filters: [{ name: 'CSV', extensions: ['csv'] }] })
    if (!destination) return
    const info = new Map(packages.map((p) => [p.path, p]))
    const rows = plan.map((p) => [p.old_name, p.new_name, info.get(p.path)?.title_id ?? '', info.get(p.path)?.title ?? '', bytes(info.get(p.path)?.size), chosen.includes(p) ? 'Yes' : 'No'])
    studio
      .exportCsv(destination, [['Original Name', 'New Name', 'Title ID', 'Title', 'Size', 'Will Rename'], ...rows])
      .then(() => notify(`Exported to ${destination}`), (e) => notify(String(e), 'bad'))
  }

  const insert = (token: string) => {
    const at = field.current?.selectionStart ?? template.length
    setTemplate(template.slice(0, at) + token + template.slice(field.current?.selectionEnd ?? at))
    field.current?.focus()
  }

  return (
    <div className="grid items-start gap-4 lg:grid-cols-[20rem_minmax(0,1fr)]">
      <div className="space-y-4">
        <Panel title="Packages">
          <div className="space-y-3">
            <p className="text-muted">Drop .pkg files or folders here, or choose them.</p>
            <div className="flex flex-wrap gap-2">
              <Button onClick={async () => {
                const files = await open({ multiple: true, title: 'Choose .pkg files', filters: [{ name: 'Packages', extensions: ['pkg'] }] })
                if (files?.length) load(Array.isArray(files) ? files : [files])
              }}>
                Choose files…
              </Button>
              <Button onClick={async () => {
                const folder = await pickFolder('Choose a folder of .pkg files')
                if (folder) load([folder])
              }}>
                Choose folder…
              </Button>
            </div>
            {paths.length > 0 && <p className="break-all text-muted">{paths.length === 1 ? paths[0] : `${paths.length} items`}</p>}
          </div>
        </Panel>
        <Panel title="New name">
          <div className="space-y-3">
            <TextField ref={field} label="Template" value={template} error={template.trim() ? undefined : 'Enter a template.'} onChange={(e) => setTemplate(e.currentTarget.value)} />
            <div className="flex flex-wrap gap-1.5">
              {TOKENS.map((token) => <Button key={token} size="small" onClick={() => insert(token)}>{token}</Button>)}
            </div>
            <label className="flex items-center justify-between gap-3">
              Preset
              <select className="min-w-0 flex-1" value={PRESETS.includes(template) ? template : ''} onChange={(e) => setTemplate(e.currentTarget.value)}>
                <option value="" disabled>Custom</option>
                {PRESETS.map((value) => <option key={value}>{value}</option>)}
              </select>
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={dashes} onChange={(e) => setDashes(e.currentTarget.checked)} />
              Replace spaces with dashes
            </label>
          </div>
        </Panel>
      </div>

      <Panel
        title="Preview"
        actions={
          <>
            {scanning && <Button variant="danger" onClick={stop}>Stop · {found} found</Button>}
            <Button disabled={!plan.length} onClick={exportCsv}>Export CSV…</Button>
            <Button variant="primary" disabled={busy || scanning || !chosen.length} onClick={apply}>{busy ? 'Renaming…' : `Rename ${chosen.length}`}</Button>
          </>
        }
      >
        {conflicts > 0 && <div className="mb-3"><Notice>{conflicts} file(s) would share a name with another package, so they are left alone. Add [VER] or [CATEGORY] to tell them apart.</Notice></div>}
        {plan.length ? (
          <div className="overflow-x-auto">
            <table>
              <thead><tr><th><span className="sr-only">Rename</span></th><th>Current name</th><th>New name</th><th>Result</th></tr></thead>
              <tbody>
                {plan.map((p) => (
                  <tr key={p.path}>
                    <td>
                      <input
                        type="checkbox"
                        aria-label={`Rename ${p.old_name}`}
                        disabled={p.status !== 'rename'}
                        checked={p.status === 'rename' && !skip.has(p.path)}
                        onChange={(e) => {
                          const next = new Set(skip)
                          if (e.currentTarget.checked) next.delete(p.path)
                          else next.add(p.path)
                          setSkip(next)
                        }}
                      />
                    </td>
                    <td className="break-all text-muted" title={p.path}>{p.old_name}</td>
                    <td className="break-all">{p.new_name}</td>
                    <td>{p.status === 'conflict' ? <Badge value="blocked" label="Name taken" /> : p.status === 'unchanged' ? <Badge value="unchanged" label="No change" /> : <Badge value="completed" label="Rename" />}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <Empty>{scanning ? 'Reading packages…' : 'No packages loaded.'}</Empty>
        )}
      </Panel>
    </div>
  )
}
