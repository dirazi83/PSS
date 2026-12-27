import { useCallback, useEffect, useRef, useState } from 'react'
import { Button, TextField } from 'open-glass-ui'
import { ftp, type Entry, type Site } from '../ftp'
import { listen, open } from '../platform'
import { Bar, bytes, confirmAction, Empty, Notice, Panel, useShell } from '../ui'

const blankSite = (): Site => ({
  id: '', name: '', host: '', port: 21, user: '', password: '', anonymous: false, passive: true, remote_dir: '/',
})

const join = (base: string, name: string) => (base === '/' ? `/${name}` : `${base.replace(/\/$/, '')}/${name}`)
const parent = (path: string) => {
  const trimmed = path.replace(/\/+$/, '')
  const at = trimmed.lastIndexOf('/')
  return at <= 0 ? '/' : trimmed.slice(0, at)
}

export default function FtpClient() {
  const { notify } = useShell()
  const [form, setForm] = useState<Site>(blankSite)
  const [sites, setSites] = useState<Site[]>([])
  const [connected, setConnected] = useState(false)
  const [cwd, setCwd] = useState('/')
  const [entries, setEntries] = useState<Entry[]>([])
  const [selected, setSelected] = useState<string>('')
  const [newName, setNewName] = useState('')
  const [busy, setBusy] = useState(false)
  const [transfer, setTransfer] = useState<{ name: string; done: number; total: number } | null>(null)
  const [log, setLog] = useState<string[]>([])
  const logEl = useRef<HTMLDivElement>(null)

  const say = useCallback((line: string) => setLog((l) => [...l.slice(-300), `${new Date().toLocaleTimeString()} · ${line}`]), [])
  const patch = (p: Partial<Site>) => setForm((f) => ({ ...f, ...p }))

  useEffect(() => {
    import('../studio').then(({ studio }) =>
      studio.config('ftp_sites').then((s) => setSites((s.sites as Site[]) ?? []), () => {}),
    )
  }, [])

  useEffect(() => {
    const un = listen<[string, number, number]>('ftp:progress', ({ payload: [name, done, total] }) => setTransfer({ name, done, total }))
    return () => { un.then((off) => off()) }
  }, [])

  useEffect(() => { logEl.current?.scrollTo({ top: logEl.current.scrollHeight }) }, [log])

  const list = useCallback(async (path: string) => {
    try {
      const rows = await ftp.list(path)
      setEntries(rows)
      setCwd(path)
      setSelected('')
    } catch (e) {
      notify(String(e), 'bad')
      say(`list ${path} failed: ${e}`)
    }
  }, [notify, say])

  const connect = async () => {
    if (!form.host) return notify('Enter a host', 'bad')
    setBusy(true)
    try {
      const welcome = await ftp.connect(form)
      setConnected(true)
      say(`connected: ${welcome.trim()}`)
      await list(form.remote_dir || '/')
    } catch (e) {
      notify(String(e), 'bad')
      say(`connect failed: ${e}`)
    } finally {
      setBusy(false)
    }
  }

  const disconnect = async () => {
    await ftp.disconnect().catch(() => {})
    setConnected(false)
    setEntries([])
    say('disconnected')
  }

  const saveSite = async () => {
    const { studio } = await import('../studio')
    const id = form.id || (crypto.randomUUID?.() ?? String(Date.now()))
    const site = { ...form, id, name: form.name || form.host, remote_dir: cwd || form.remote_dir || '/' }
    const next = form.id ? sites.map((s) => (s.id === id ? site : s)) : [...sites, site]
    setSites(next)
    setForm(site)
    await studio.saveConfig('ftp_sites', { sites: next }).then(() => notify('Site saved'), (e) => notify(String(e), 'bad'))
  }

  const pickSite = (id: string) => {
    const site = sites.find((s) => s.id === id)
    setForm(site ? { ...site } : blankSite())
  }

  const onRow = (e: Entry) => {
    if (e.is_dir) list(join(cwd, e.name))
    else setSelected(e.name === selected ? '' : e.name)
  }

  const download = async () => {
    if (!selected) return
    const dir = await open({ directory: true, title: `Download ${selected} into…` })
    if (!dir || Array.isArray(dir)) return
    setBusy(true)
    say(`↓ ${selected}`)
    try {
      await ftp.download(join(cwd, selected), `${dir}/${selected}`)
      say(`✓ downloaded ${selected}`)
      notify(`Downloaded ${selected}`)
    } catch (e) {
      notify(String(e), 'bad')
      say(`download failed: ${e}`)
    } finally {
      setBusy(false)
      setTransfer(null)
    }
  }

  const upload = async () => {
    const file = await open({ multiple: false, title: 'Choose a file to upload' })
    if (!file || Array.isArray(file)) return
    const name = file.split('/').pop() ?? 'upload'
    setBusy(true)
    say(`↑ ${name}`)
    try {
      await ftp.upload(file, join(cwd, name))
      say(`✓ uploaded ${name}`)
      notify(`Uploaded ${name}`)
      await list(cwd)
    } catch (e) {
      notify(String(e), 'bad')
      say(`upload failed: ${e}`)
    } finally {
      setBusy(false)
      setTransfer(null)
    }
  }

  const mkdir = async () => {
    if (!newName.trim()) return
    try {
      await ftp.mkdir(join(cwd, newName.trim()))
      setNewName('')
      await list(cwd)
    } catch (e) {
      notify(String(e), 'bad')
    }
  }

  const renameSelected = async () => {
    if (!selected || !newName.trim()) return
    try {
      await ftp.rename(join(cwd, selected), join(cwd, newName.trim()))
      setNewName('')
      await list(cwd)
    } catch (e) {
      notify(String(e), 'bad')
    }
  }

  const removeSelected = async () => {
    if (!selected) return
    const entry = entries.find((e) => e.name === selected)
    if (!entry) return
    if (!(await confirmAction(`Delete ${selected}${entry.is_dir ? ' (must be empty)' : ''}?`, 'Delete on the console'))) return
    try {
      await ftp.delete(join(cwd, selected), entry.is_dir)
      await list(cwd)
    } catch (e) {
      notify(String(e), 'bad')
    }
  }

  return (
    <div className="grid items-start gap-4 lg:grid-cols-[20rem_minmax(0,1fr)]">
      <div className="space-y-4">
        <Panel title="Connection">
          <div className="space-y-3">
            {sites.length > 0 && (
              <label className="flex items-center justify-between gap-3">
                Saved site
                <select className="min-w-0 flex-1" value={form.id} onChange={(e) => pickSite(e.currentTarget.value)}>
                  <option value="">New…</option>
                  {sites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
                </select>
              </label>
            )}
            <TextField label="Name" value={form.name} onChange={(e) => patch({ name: e.currentTarget.value })} />
            <div className="flex gap-2">
              <TextField label="Host" value={form.host} onChange={(e) => patch({ host: e.currentTarget.value })} />
              <TextField label="Port" type="number" value={String(form.port)} onChange={(e) => patch({ port: Number(e.currentTarget.value) || 21 })} />
            </div>
            <TextField label="User" value={form.user} onChange={(e) => patch({ user: e.currentTarget.value })} disabled={form.anonymous} />
            <TextField label="Password" type="password" value={form.password} onChange={(e) => patch({ password: e.currentTarget.value })} disabled={form.anonymous} />
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={form.anonymous} onChange={(e) => patch({ anonymous: e.currentTarget.checked })} />
              Anonymous
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={form.passive} onChange={(e) => patch({ passive: e.currentTarget.checked })} />
              Passive mode
            </label>
            <div className="flex flex-wrap gap-2">
              {connected
                ? <Button variant="danger" onClick={disconnect}>Disconnect</Button>
                : <Button variant="primary" disabled={busy} onClick={connect}>{busy ? 'Connecting…' : 'Connect'}</Button>}
              <Button onClick={saveSite}>Save site</Button>
            </div>
            <p className="text-muted">Passwords are stored in the app's config file (owner-only), not the OS keyring.</p>
          </div>
        </Panel>
      </div>

      <Panel
        title={connected ? cwd : 'Remote files'}
        actions={connected && (
          <>
            <Button size="small" onClick={() => list(parent(cwd))} disabled={cwd === '/'}>Up</Button>
            <Button size="small" onClick={() => list(cwd)}>Refresh</Button>
            <Button size="small" onClick={upload} disabled={busy}>Upload file…</Button>
            <Button size="small" disabled={!selected || busy} onClick={download}>Download</Button>
            <Button size="small" variant="danger" disabled={!selected || busy} onClick={removeSelected}>Delete</Button>
          </>
        )}
      >
        {!connected ? (
          <Empty>Not connected. Enter a host and connect to browse the console.</Empty>
        ) : (
          <div className="space-y-3">
            <div className="flex flex-wrap items-end gap-2">
              <TextField label="Name" placeholder="new folder / rename to" value={newName} onChange={(e) => setNewName(e.currentTarget.value)} />
              <Button size="small" onClick={mkdir} disabled={!newName.trim()}>New folder</Button>
              <Button size="small" onClick={renameSelected} disabled={!selected || !newName.trim()}>Rename selected</Button>
            </div>
            {transfer && (
              <div>
                <div className="mb-1 flex justify-between gap-4 text-xs text-muted">
                  <span className="truncate">{transfer.name} · {bytes(transfer.done)} / {bytes(transfer.total)}</span>
                  <button className="text-bad underline" onClick={() => ftp.cancel()}>Cancel</button>
                </div>
                <Bar done={transfer.done} total={transfer.total} />
              </div>
            )}
            {entries.length ? (
              <div className="overflow-x-auto">
                <table>
                  <thead><tr><th>Name</th><th>Size</th><th>Modified</th></tr></thead>
                  <tbody>
                    {entries.map((e) => (
                      <tr key={e.name} data-selected={e.name === selected || undefined} onClick={() => onRow(e)} style={{ cursor: 'pointer' }}>
                        <td className="break-all">{e.is_dir ? '📁 ' : ''}{e.name}</td>
                        <td>{e.is_dir ? '' : bytes(e.size)}</td>
                        <td className="text-muted">{e.modified}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <Empty>Empty folder.</Empty>
            )}
            <div className="mt-2">
              <Notice tone="info">Folder transfers and pause/resume aren't ported yet — single files only.</Notice>
            </div>
            <div ref={logEl} className="max-h-40 overflow-auto whitespace-pre-wrap font-mono text-xs text-muted">{log.join('\n')}</div>
          </div>
        )}
      </Panel>
    </div>
  )
}
