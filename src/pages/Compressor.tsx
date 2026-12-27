import { useCallback, useEffect, useRef, useState } from 'react'
import { Button, TextField } from 'open-glass-ui'
import { compressor, defaultSettings, type GameDir, type PackSettings } from '../compressor'
import { listen, open } from '../platform'
import { studio } from '../studio'
import { Badge, Bar, Empty, Notice, Panel, pickFolder, useShell } from '../ui'

const EXT: Record<PackSettings['output_format'], string> = { ffpfsc: 'ffpfsc', ffpfs: 'ffpfs', exfat: 'exfat' }
const safeName = (n: string) => n.replace(/[<>:"/\\|?*\u0000-\u001f]/g, '-').replace(/[ .]+$/, '') || 'image'
const parentOf = (p: string) => p.split('/').slice(0, -1).join('/')

type RowState = { pct: number; phase: string; status: '' | 'running' | 'done' | 'failed'; message?: string }

export default function Compressor() {
  const { notify } = useShell()
  const [settings, setSettings] = useState<PackSettings>(defaultSettings)
  const [python, setPython] = useState('')
  const [mkpfsRoot, setMkpfsRoot] = useState('')
  const [games, setGames] = useState<GameDir[]>([])
  const [picked, setPicked] = useState<Set<string>>(new Set())
  const [rows, setRows] = useState<Record<number, RowState>>({})
  const [busy, setBusy] = useState(false)
  const [log, setLog] = useState<string[]>([])
  const logEl = useRef<HTMLDivElement>(null)
  const patch = (p: Partial<PackSettings>) => setSettings((s) => ({ ...s, ...p }))

  useEffect(() => {
    studio.config('ps5').then((c) => {
      if (c.settings) setSettings({ ...defaultSettings(), ...(c.settings as PackSettings) })
      if (typeof c.python === 'string') setPython(c.python)
      if (typeof c.mkpfs_root === 'string') setMkpfsRoot(c.mkpfs_root)
    }, () => {})
  }, [])

  useEffect(() => {
    const subs = [
      listen<[number, number, string]>('compress:progress', ({ payload: [i, pct, phase] }) =>
        setRows((r) => ({ ...r, [i]: { ...r[i], pct, phase, status: 'running' } })),
      ),
      listen<[number, string]>('compress:log', ({ payload: [i, line] }) =>
        setLog((l) => [...l.slice(-300), `[${i}] ${line}`]),
      ),
    ]
    return () => subs.forEach((s) => s.then((off) => off()))
  }, [])

  useEffect(() => { logEl.current?.scrollTo({ top: logEl.current.scrollHeight }) }, [log])

  const scan = async () => {
    const dir = await pickFolder('Choose a folder of PS5 game dumps')
    if (!dir) return
    setBusy(true)
    try {
      const found = await compressor.scan([dir])
      setGames(found)
      setPicked(new Set(found.map((g) => g.source_dir)))
      if (!found.length) notify('No PS5 game dumps found there', 'bad')
    } catch (e) {
      notify(String(e), 'bad')
    } finally {
      setBusy(false)
    }
  }

  const saveSettings = async () => {
    await studio.saveConfig('ps5', { settings, python, mkpfs_root: mkpfsRoot }).then(
      () => notify('Settings saved'),
      (e) => notify(String(e), 'bad'),
    )
  }

  const outputFor = useCallback(
    (g: GameDir) => `${settings.output_dir || parentOf(g.source_dir)}/${safeName(g.name)}.${EXT[settings.output_format]}`,
    [settings.output_dir, settings.output_format],
  )

  const compress = async () => {
    const jobs = games.map((g, i) => ({ g, i })).filter(({ g }) => picked.has(g.source_dir))
    if (!jobs.length) return
    setBusy(true)
    setRows({})
    let ok = 0
    for (const { g, i } of jobs) {
      setRows((r) => ({ ...r, [i]: { pct: 0, phase: 'start', status: 'running' } }))
      try {
        const out = await compressor.pack(i, g.source_dir, outputFor(g), settings, python, mkpfsRoot)
        setRows((r) => ({ ...r, [i]: { pct: 100, phase: 'done', status: 'done', message: out } }))
        ok++
      } catch (e) {
        setRows((r) => ({ ...r, [i]: { pct: 0, phase: '', status: 'failed', message: String(e) } }))
        if (String(e) === 'cancelled') break
      }
    }
    setBusy(false)
    notify(`Compressed ${ok} of ${jobs.length}`, ok === jobs.length ? 'good' : 'bad')
  }

  const extract = async () => {
    const image = await open({ multiple: false, title: 'Choose a .ffpfs / .ffpfsc / .exfat image' })
    if (!image || Array.isArray(image)) return
    const outDir = await pickFolder('Extract into…')
    if (!outDir) return
    setBusy(true)
    try {
      await compressor.unpack(0, image, outDir, python, mkpfsRoot)
      notify(`Extracted into ${outDir}`)
    } catch (e) {
      notify(String(e), 'bad')
    } finally {
      setBusy(false)
    }
  }

  const toggle = (src: string) =>
    setPicked((p) => {
      const next = new Set(p)
      next.has(src) ? next.delete(src) : next.add(src)
      return next
    })

  return (
    <div className="grid items-start gap-4 lg:grid-cols-[20rem_minmax(0,1fr)]">
      <div className="space-y-4">
        <Panel title="Output">
          <div className="space-y-3">
            <label className="flex items-center justify-between gap-3">
              Format
              <select className="min-w-0 flex-1" value={settings.output_format} onChange={(e) => patch({ output_format: e.currentTarget.value as PackSettings['output_format'] })}>
                <option value="ffpfsc">Compressed PFS (.ffpfsc)</option>
                <option value="ffpfs">Uncompressed PFS (.ffpfs)</option>
                <option value="exfat">Raw exFAT (.exfat)</option>
              </select>
            </label>
            {settings.output_format === 'ffpfsc' && (
              <label className="flex items-center justify-between gap-3">
                Level {settings.compression_level}
                <input type="range" min={0} max={9} value={settings.compression_level} onChange={(e) => patch({ compression_level: Number(e.currentTarget.value) })} />
              </label>
            )}
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={settings.shadowmount_compatible} onChange={(e) => patch({ shadowmount_compatible: e.currentTarget.checked })} />
              ShadowMountPlus compatible (≥32 KiB blocks)
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={settings.verify} onChange={(e) => patch({ verify: e.currentTarget.checked })} />
              Verify after packing
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={settings.low_memory} onChange={(e) => patch({ low_memory: e.currentTarget.checked })} />
              Low-memory (one worker)
            </label>
            <Button size="small" onClick={async () => { const d = await pickFolder('Output folder'); if (d) patch({ output_dir: d }) }}>
              {settings.output_dir || 'Output folder: beside each game'}
            </Button>
          </div>
        </Panel>
        <Panel title="MkPFS engine">
          <div className="space-y-3">
            <TextField label="Python" placeholder="python3" hint="Interpreter where MkPFS is installed (e.g. a venv's python)" value={python} onChange={(e) => setPython(e.currentTarget.value)} />
            <TextField label="MkPFS folder" hint="Only needed if MkPFS isn't pip-installed; its source folder" value={mkpfsRoot} onChange={(e) => setMkpfsRoot(e.currentTarget.value)} />
            <Button size="small" onClick={saveSettings}>Save settings</Button>
            <Notice tone="info">Packing runs the external <code>mkpfs</code> tool. Install it once with <code>pip install ./MkPFS</code> (it needs zlib-ng), then set Python to that interpreter.</Notice>
          </div>
        </Panel>
      </div>

      <Panel
        title="Games"
        actions={
          <>
            <Button size="small" onClick={scan} disabled={busy}>Add folder…</Button>
            <Button size="small" onClick={extract} disabled={busy}>Extract image…</Button>
            {busy && <Button size="small" variant="danger" onClick={() => compressor.cancel()}>Cancel</Button>}
            <Button variant="primary" disabled={busy || !picked.size} onClick={compress}>Compress {picked.size || ''}</Button>
          </>
        }
      >
        {games.length ? (
          <div className="overflow-x-auto">
            <table>
              <thead><tr><th><span className="sr-only">Pick</span></th><th>Game</th><th>Progress</th><th>Result</th></tr></thead>
              <tbody>
                {games.map((g, i) => {
                  const row = rows[i]
                  return (
                    <tr key={g.source_dir} data-selected={picked.has(g.source_dir) || undefined}>
                      <td><input type="checkbox" aria-label={`Compress ${g.name}`} checked={picked.has(g.source_dir)} onChange={() => toggle(g.source_dir)} /></td>
                      <td className="break-all" title={g.source_dir}>{g.name}</td>
                      <td>{row?.status === 'running' ? <Bar done={row.pct} total={100} /> : row?.phase || ''}</td>
                      <td>
                        {row?.status === 'done' && <Badge value="completed" label="Done" />}
                        {row?.status === 'failed' && <span className="text-bad" title={row.message}>Failed</span>}
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        ) : (
          <Empty>{busy ? 'Scanning…' : 'Add a folder of PS5 game dumps to compress.'}</Empty>
        )}
        <div ref={logEl} className="mt-3 max-h-40 overflow-auto whitespace-pre-wrap font-mono text-xs text-muted">{log.join('\n')}</div>
      </Panel>
    </div>
  )
}
