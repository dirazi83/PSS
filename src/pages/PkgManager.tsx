import { useEffect, useMemo, useRef, useState } from 'react'
import { Button, SearchField, SegmentedControl, TextField } from 'open-glass-ui'
import { listen, open, save } from '../platform'
import { studio, type Console as Found, type Install, type InstallMethod, type Pkg, type Planned } from '../studio'
import { Badge, Bar, bytes, confirmAction, Empty, Facts, Notice, Panel, pickFolder, reveal, useDrop, useScan, useShell } from '../ui'

const CONSOLES = ['All', 'PS4', 'PS5'] as const
const KINDS = ['All', 'Game', 'Update', 'DLC'] as const
type Console = (typeof CONSOLES)[number]
type Kind = (typeof KINDS)[number]
const KIND_LABELS: Record<Kind, string> = { All: 'All types', Game: 'Games', Update: 'Updates', DLC: 'DLC' }
/** Packages with an unknown category are listed with the games. */
const kindOf = (pkg: Pkg): Kind => (pkg.category === 'Update' || pkg.category === 'DLC' ? pkg.category : 'Game')

/** Region only shows on wide windows; it is always in the details. */
const COLUMNS: [keyof Pkg, string, string?][] = [
  ['title', 'Title'], ['console', 'Console'], ['category', 'Type'], ['title_id', 'Title ID'], ['ver', 'Version'], ['size', 'Size'],
  ['sys_ver', 'Firmware'], ['region', 'Region', 'hidden min-[1500px]:table-cell'],
]

const TOKENS = ['[TITLE]', '[TITLE_ID]', '[SIZE]', '[CATEGORY]', '[SYS_VER]', '[VER]']
const PRESETS = ['[TITLE_ID] - [TITLE]', '[TITLE] ([TITLE_ID])', '[TITLE_ID]_[TITLE]_[VER]', '[CATEGORY] - [TITLE] - [TITLE_ID]', '[TITLE] v[VER]']

const METHODS: Record<InstallMethod, string> = {
  ps4_rpi: 'PS4 · Remote PKG Installer',
  ps5_dpi_v2: 'PS5 · etaHEN DPI v2',
  ps5_dpi_v1: 'PS5 · etaHEN DPI v1',
}
const INSTALL_BADGES: Record<Install['state'], [string, string]> = {
  working: ['running', 'Installing'], done: ['completed', 'Done'], sent: ['unchanged', 'Sent'], failed: ['failed', 'Failed'],
}

const inside = (path: string, folder: string) => path === folder || [`/`, `\\`].some((slash) => path.startsWith(folder.replace(/[/\\]$/, '') + slash))
const lastPart = (path: string) => path.split(/[/\\]/).filter(Boolean).pop() ?? path

export default function PkgManager() {
  const { notify } = useShell()
  const [folders, setFolders] = useState<string[]>([])
  const [device, setDevice] = useState<Console>('All')
  const [kind, setKind] = useState<Kind>('All')
  const [search, setSearch] = useState('')
  const [sort, setSort] = useState<{ by: keyof Pkg; down: boolean }>({ by: 'title', down: false })
  const [selectedPath, setSelected] = useState<string>()
  const [cover, setCover] = useState<string | null>(null)
  const { packages, setPackages, scanning, found, scan, stop } = useScan()
  const selected = packages.find((p) => p.path === selectedPath)

  const [mode, setMode] = useState<'browse' | 'rename' | 'install'>('browse')
  const renaming = mode === 'rename'
  const [template, setTemplate] = useState(PRESETS[0])
  const [dashes, setDashes] = useState(false)
  const [plan, setPlan] = useState<Map<string, Planned>>(new Map())
  const [skip, setSkip] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  const field = useRef<HTMLInputElement>(null)

  const [ip, setIp] = useState('')
  const [method, setMethod] = useState<InstallMethod>('ps4_rpi')
  const [picked, setPicked] = useState<Set<string>>(new Set())
  const [installs, setInstalls] = useState<Map<string, Install>>(new Map())
  const [installing, setInstalling] = useState(false)
  const [checking, setChecking] = useState(false)
  const [detecting, setDetecting] = useState(false)
  const [consoles, setConsoles] = useState<Found[]>([])
  const list = useRef<HTMLDivElement>(null)

  useEffect(() => {
    studio.config('ps4').then(
      (c) => {
        setFolders(Array.isArray(c.folders) ? (c.folders as string[]) : typeof c.folder === 'string' && c.folder ? [c.folder] : [])
        if (typeof c.ps4_ip === 'string') setIp(c.ps4_ip)
        if (String(c.install_method) in METHODS) setMethod(c.install_method as InstallMethod)
      },
      (e) => notify(String(e), 'bad'),
    )
  }, [notify])

  useEffect(() => {
    const stopListening = listen<Install>('pkg-install', ({ payload }) => setInstalls((all) => new Map(all).set(payload.path, payload)))
    return () => {
      stopListening.then((off) => off())
    }
  }, [])

  const keep = (next: string[]) => {
    setFolders(next)
    // The original app reads the single `folder`.
    studio.saveConfig('ps4', { folders: next, folder: next[0] ?? '' }).catch((e) => notify(String(e), 'bad'))
  }
  const add = (paths: string[]) => {
    const next = [...new Set([...folders, ...paths])]
    keep(next)
    scan(next)
  }
  const remove = (folder: string) => {
    const next = folders.filter((f) => f !== folder)
    keep(next)
    setPackages((all) => all.filter((p) => next.some((f) => inside(p.path, f))))
  }
  useDrop('pkg', (paths) => !busy && add(paths))

  useEffect(() => {
    let current = true
    setCover(null)
    if (selected) studio.cover(selected.path).then((src) => current && setCover(src), () => {})
    return () => {
      current = false
    }
  }, [selected?.path])

  useEffect(() => {
    // Never leave the old names on screen while the new ones are worked out.
    setPlan(new Map())
    if (!renaming || !packages.length) return
    let current = true
    // Planning looks at every file, so wait for a pause in the typing.
    const timer = setTimeout(() => {
      studio.planRename(packages, template, dashes).then(
        (items) => current && setPlan(new Map(items.map((item) => [item.path, item]))),
        (e) => current && notify(String(e), 'bad'),
      )
    }, 300)
    return () => {
      current = false
      clearTimeout(timer)
    }
  }, [renaming, packages, template, dashes, notify])

  const onDevice = useMemo(() => packages.filter((p) => device === 'All' || p.console === device), [packages, device])
  const rows = useMemo(() => {
    const text = search.trim().toLowerCase()
    const { by, down } = sort
    return onDevice
      .filter((p) => (kind === 'All' || kindOf(p) === kind) && (!text || [p.title, p.title_id, p.content_id, p.region, p.path].some((v) => v.toLowerCase().includes(text))))
      .sort((a, b) => {
        const [x, y] = [a[by], b[by]]
        const order = typeof x === 'number' ? x - (y as number) : x.localeCompare(y as string, undefined, { numeric: true })
        return down ? -order : order
      })
  }, [onDevice, kind, search, sort])

  // Typing a letter jumps to the first package that starts with it, as in Finder.
  useEffect(() => {
    const jump = (e: KeyboardEvent) => {
      const typing = (e.target as Element).closest?.('input:not([type=checkbox]), select, textarea, [contenteditable]')
      if (typing || e.metaKey || e.ctrlKey || e.altKey || e.key.length !== 1 || e.key === ' ' || !list.current?.offsetParent) return
      const index = rows.findIndex((p) => (renaming ? lastPart(p.path) : p.title).toLowerCase().startsWith(e.key.toLowerCase()))
      if (index < 0) return
      setSelected(rows[index].path)
      list.current.querySelectorAll('tbody tr')[index].scrollIntoView({ block: 'start' })
    }
    window.addEventListener('keydown', jump)
    return () => window.removeEventListener('keydown', jump)
  }, [rows, renaming])

  // Only what the filters show is ever renamed.
  const planned = rows.flatMap((p) => plan.get(p.path) ?? [])
  const possible = planned.filter((p) => p.status === 'rename')
  const chosen = possible.filter((p) => !skip.has(p.path))
  const conflicts = planned.filter((p) => p.status === 'conflict').length

  const toggle = (paths: string[], on: boolean) => {
    const next = new Set(skip)
    for (const path of paths) on ? next.delete(path) : next.add(path)
    setSkip(next)
  }

  const apply = async () => {
    if (!(await confirmAction(`Rename ${chosen.length} file(s)?\n\nThis cannot be undone from the app. Export the list first if you may need the old names.`, 'Rename packages'))) return
    setBusy(true)
    try {
      const results = await studio.applyRename(chosen.map(({ path, new_name }) => ({ path, new_name })))
      const failed = results.filter((r) => r.error)
      notify(`Renamed ${results.length - failed.length} of ${results.length} file(s)`, failed.length ? 'bad' : 'good')
      failed.slice(0, 3).forEach((r) => notify(r.error!, 'bad'))
      const moved = new Map(results.flatMap((r) => (r.new_path ? [[r.path, r.new_path] as const] : [])))
      setPackages((all) => all.map((p) => ({ ...p, path: moved.get(p.path) ?? p.path })))
      setSelected((path) => path && (moved.get(path) ?? path))
      // Single files can be in the list too, and may just have been renamed.
      if (folders.some((f) => moved.has(f))) keep(folders.map((f) => moved.get(f) ?? f))
    } catch (error) {
      notify(String(error), 'bad')
    } finally {
      setBusy(false)
    }
  }

  // A game goes before its updates and DLC, which need it.
  const queue = packages.filter((p) => picked.has(p.path)).sort((a, b) => KINDS.indexOf(kindOf(a)) - KINDS.indexOf(kindOf(b)))
  const pick = (paths: string[], on: boolean) => {
    const next = new Set(picked)
    for (const path of paths) on ? next.add(path) : next.delete(path)
    setPicked(next)
  }

  const saveConsole = (values: { ps4_ip?: string; install_method?: InstallMethod }) =>
    studio.saveConfig('ps4', values).catch((e) => notify(String(e), 'bad'))

  const checkConsole = async () => {
    setChecking(true)
    await studio.checkConsole(method, ip).then(() => notify('The console is ready to install', 'good'), (e) => notify(String(e), 'bad'))
    setChecking(false)
  }

  const choose = (found: Found) => {
    const next: InstallMethod = found.kind === 'PS4' ? 'ps4_rpi' : found.kind !== 'PS5' ? method : found.ports.includes(9090) && !found.ports.includes(12800) ? 'ps5_dpi_v1' : 'ps5_dpi_v2'
    setIp(found.ip)
    setMethod(next)
    setConsoles([])
    saveConsole({ ps4_ip: found.ip, install_method: next })
    const what = found.announced ? `Found ${found.name || found.kind} at ${found.ip}` : `Possible ${found.kind} at ${found.ip}, going by its open ports`
    const ready = found.ports.includes(next === 'ps5_dpi_v1' ? 9090 : 12800)
    notify(ready ? what : `${what}. Its installer is not running yet`, ready ? 'good' : 'bad')
  }

  const detect = async () => {
    setDetecting(true)
    setConsoles([])
    try {
      const found = await studio.detectConsoles()
      if (found.length === 1) choose(found[0])
      else if (found.length) setConsoles(found)
      else notify('No console found. Check that it is on and on the same network, or type its IP address.', 'bad')
    } catch (error) {
      notify(String(error), 'bad')
    } finally {
      setDetecting(false)
    }
  }

  const install = async () => {
    setBusy(true)
    setInstalling(true)
    setInstalls(new Map())
    try {
      const results = await studio.install(method, ip, queue.map((p) => p.path))
      setInstalls(new Map(results.map((r) => [r.path, r])))
      const failed = results.filter((r) => r.state === 'failed').length
      notify(failed ? `${failed} of ${results.length} package(s) failed; see the Status column` : `${results.length} package(s) sent to the console`, failed ? 'bad' : 'good')
      // Failed and unsent packages stay ticked for another try.
      pick(results.filter((r) => r.state !== 'failed').map((r) => r.path), false)
    } catch (error) {
      notify(String(error), 'bad')
    } finally {
      setInstalling(false)
      setBusy(false)
    }
  }

  const exportCsv = async () => {
    const destination = await save({ title: 'Export the rename list', defaultPath: 'rename_list.csv', filters: [{ name: 'CSV', extensions: ['csv'] }] })
    if (!destination) return
    const willRename = new Set(chosen.map((p) => p.path))
    const lines = rows.map((p) => [lastPart(p.path), plan.get(p.path)?.new_name ?? '', p.title_id, p.title, bytes(p.size), willRename.has(p.path) ? 'Yes' : 'No'])
    studio
      .exportCsv(destination, [['Original Name', 'New Name', 'Title ID', 'Title', 'Size', 'Will Rename'], ...lines])
      .then(() => notify(`Exported to ${destination}`), (e) => notify(String(e), 'bad'))
  }

  const insert = (token: string) => {
    const at = field.current?.selectionStart ?? template.length
    setTemplate(template.slice(0, at) + token + template.slice(field.current?.selectionEnd ?? at))
    field.current?.focus()
  }

  return (
    <div className="flex h-full flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        {folders.map((folder) => (
          <span key={folder} title={folder} className="flex h-6 max-w-64 items-center gap-1.5 rounded-[7px] bg-panel pr-1 pl-2.5">
            <span className="truncate">{lastPart(folder)}</span>
            <button type="button" className="px-1 text-muted disabled:opacity-40" aria-label={`Remove ${folder} from the list`} disabled={scanning || busy} onClick={() => remove(folder)}>×</button>
          </span>
        ))}
        <Button disabled={scanning || busy} onClick={async () => {
          const chosenFolder = await pickFolder('Choose a folder of PS4 or PS5 .pkg files')
          if (chosenFolder) add([chosenFolder])
        }}>
          Add folder…
        </Button>
        <Button disabled={scanning || busy} onClick={async () => {
          const files = await open({ multiple: true, title: 'Choose .pkg files', filters: [{ name: 'Packages', extensions: ['pkg'] }] })
          if (files?.length) add(Array.isArray(files) ? files : [files])
        }}>
          Add files…
        </Button>
        <span className="flex-1" />
        <Button aria-pressed={renaming} disabled={!packages.length || busy} onClick={() => setMode(renaming ? 'browse' : 'rename')}>{renaming ? 'Done renaming' : 'Rename files…'}</Button>
        <Button aria-pressed={mode === 'install'} disabled={!packages.length || busy} onClick={() => setMode(mode === 'install' ? 'browse' : 'install')}>{mode === 'install' ? 'Done installing' : 'Install…'}</Button>
        {scanning
          ? <Button variant="danger" onClick={stop}>Stop · {found} found</Button>
          : <Button variant="primary" disabled={!folders.length || busy} onClick={() => scan(folders)}>{packages.length ? 'Rescan' : 'Scan'}</Button>}
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <SegmentedControl
          aria-label="Console"
          value={device}
          onValueChange={setDevice}
          items={CONSOLES.map((value) => ({ value, label: `${value} (${packages.filter((p) => value === 'All' || p.console === value).length})` }))}
        />
        <SegmentedControl
          aria-label="Package type"
          value={kind}
          onValueChange={setKind}
          items={KINDS.map((value) => ({ value, label: `${KIND_LABELS[value]} (${onDevice.filter((p) => value === 'All' || kindOf(p) === value).length})` }))}
        />
        <div className="min-w-48 flex-1">
          <SearchField label="Filter packages" value={search} onValueChange={setSearch} placeholder="Filter by title, ID, region or path" />
        </div>
      </div>

      {renaming && (
        <Panel>
          <div className="space-y-3">
            <div className="flex flex-wrap items-end gap-2">
              <div className="min-w-56 flex-1">
                <TextField ref={field} label="New name" value={template} error={template.trim() ? undefined : 'Enter a template.'} onChange={(e) => setTemplate(e.currentTarget.value)} />
              </div>
              <select aria-label="Preset" value={PRESETS.includes(template) ? template : ''} onChange={(e) => setTemplate(e.currentTarget.value)}>
                <option value="" disabled>Custom</option>
                {PRESETS.map((value) => <option key={value}>{value}</option>)}
              </select>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {TOKENS.map((token) => <Button key={token} size="small" onClick={() => insert(token)}>{token}</Button>)}
              <label className="ml-2 flex items-center gap-2">
                <input type="checkbox" checked={dashes} onChange={(e) => setDashes(e.currentTarget.checked)} />
                Replace spaces with dashes
              </label>
              <span className="flex-1" />
              <Button disabled={!planned.length} onClick={exportCsv}>Export CSV…</Button>
              <Button variant="primary" disabled={busy || scanning || !chosen.length} onClick={apply}>{busy ? 'Renaming…' : `Rename ${chosen.length}`}</Button>
            </div>
            {conflicts > 0 && <Notice>{conflicts} file(s) would share a name with another package, so they are left alone. Add [VER] or [CATEGORY] to tell them apart.</Notice>}
          </div>
        </Panel>
      )}

      {mode === 'install' && (
        <Panel>
          <div className="space-y-3">
            <div className="flex flex-wrap items-end gap-2">
              <div className="min-w-40 flex-1">
                <TextField label="Console IP address" placeholder="192.168.1.20" value={ip} disabled={installing} onChange={(e) => setIp(e.currentTarget.value)} onBlur={() => saveConsole({ ps4_ip: ip.trim() })} />
              </div>
              <select
                aria-label="Installer on the console"
                value={method}
                disabled={installing}
                onChange={(e) => {
                  const next = e.currentTarget.value as InstallMethod
                  setMethod(next)
                  saveConsole({ install_method: next })
                }}
              >
                {Object.entries(METHODS).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
              </select>
              <Button disabled={detecting || installing} onClick={detect}>{detecting ? 'Searching…' : 'Auto-detect'}</Button>
              <Button disabled={checking || installing || !ip.trim()} onClick={checkConsole}>{checking ? 'Checking…' : 'Check connection'}</Button>
              {installing
                ? <Button variant="danger" onClick={() => studio.stopInstall()}>Stop</Button>
                : <Button variant="primary" disabled={busy || scanning || !queue.length || !ip.trim()} onClick={install}>{queue.length ? `Install ${queue.length} (${bytes(queue.reduce((sum, p) => sum + p.size, 0))})` : 'Install'}</Button>}
            </div>
            {consoles.length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5">
                Choose your console:
                {consoles.map((found) => <Button key={found.ip} size="small" onClick={() => choose(found)}>{[found.name || (found.announced ? found.kind : `${found.kind}?`), found.ip].join(' · ')}</Button>)}
              </div>
            )}
            <p className="text-muted">Tick the packages to install. The console downloads them from this computer, so keep the app open until it finishes.</p>
            {method === 'ps4_rpi' && queue.some((p) => p.console === 'PS5') && <Notice>PS5 packages do not install on a PS4. Choose a PS5 installer for them.</Notice>}
          </div>
        </Panel>
      )}

      {/* The list and the details scroll separately, so the details stay in view. */}
      <div className={`grid min-h-0 flex-1 gap-4 xl:grid-cols-[minmax(0,1fr)_20rem] ${mode === 'browse' ? 'grid-cols-[minmax(0,1fr)_16rem]' : ''}`}>
        <div ref={list} className="overflow-auto rounded-[14px] border border-line px-2 pb-2">
          {rows.length ? (
            <table>
              <thead className="sticky top-0 z-1 bg-canvas">
                {renaming ? (
                  <tr>
                    <th>
                      <input type="checkbox" aria-label="Rename all shown" disabled={!possible.length} checked={possible.length > 0 && chosen.length === possible.length} onChange={(e) => toggle(possible.map((p) => p.path), e.currentTarget.checked)} />
                    </th>
                    <th>Console</th><th>Current name</th><th>New name</th><th>Result</th>
                  </tr>
                ) : mode === 'install' ? (
                  <tr>
                    <th>
                      <input type="checkbox" aria-label="Install all shown" disabled={busy} checked={rows.every((p) => picked.has(p.path))} onChange={(e) => pick(rows.map((p) => p.path), e.currentTarget.checked)} />
                    </th>
                    <th>Title</th><th>Console</th><th>Type</th><th>Version</th><th>Size</th><th>Status</th>
                  </tr>
                ) : (
                  <tr>
                    {COLUMNS.map(([key, label, extra]) => (
                      <th key={key} className={extra} aria-sort={sort.by === key ? (sort.down ? 'descending' : 'ascending') : undefined}>
                        <button type="button" className="whitespace-nowrap hover:text-ink" onClick={() => setSort({ by: key, down: sort.by === key && !sort.down })}>
                          {label} {sort.by === key && (sort.down ? '↓' : '↑')}
                        </button>
                      </th>
                    ))}
                  </tr>
                )}
              </thead>
              <tbody>
                {rows.map((p) => {
                  const next = plan.get(p.path)
                  const status = installs.get(p.path)
                  return (
                    <tr key={p.path} className="scroll-mt-9" onClick={() => setSelected(p.path)} data-selected={selected?.path === p.path || undefined}>
                      {renaming ? (
                        <>
                          <td>
                            <input
                              type="checkbox"
                              aria-label={`Rename ${lastPart(p.path)}`}
                              disabled={next?.status !== 'rename'}
                              checked={next?.status === 'rename' && !skip.has(p.path)}
                              onClick={(e) => e.stopPropagation()}
                              onChange={(e) => toggle([p.path], e.currentTarget.checked)}
                            />
                          </td>
                          <td><Badge value={p.console} /></td>
                          <td className="break-all" title={p.path}>{lastPart(p.path)}</td>
                          <td className="break-all">{next?.new_name ?? '…'}</td>
                          <td>{next && (next.status === 'conflict' ? <Badge value="blocked" label="Name taken" /> : next.status === 'unchanged' ? <Badge value="unchanged" label="No change" /> : <Badge value="completed" label="Rename" />)}</td>
                        </>
                      ) : mode === 'install' ? (
                        <>
                          <td>
                            <input
                              type="checkbox"
                              aria-label={`Install ${p.title || lastPart(p.path)}`}
                              disabled={busy}
                              checked={picked.has(p.path)}
                              onClick={(e) => e.stopPropagation()}
                              onChange={(e) => pick([p.path], e.currentTarget.checked)}
                            />
                          </td>
                          <td className="font-medium">{p.title || '(no title)'}</td>
                          <td><Badge value={p.console} /></td>
                          <td>{kindOf(p)}</td>
                          <td>{p.ver}</td>
                          <td className="whitespace-nowrap">{bytes(p.size)}</td>
                          <td className="min-w-40">
                            {status ? (
                              <>
                                <Badge value={INSTALL_BADGES[status.state][0]} label={INSTALL_BADGES[status.state][1]} /> {status.message}
                                {status.state === 'working' && <Bar done={status.percent} total={100} />}
                              </>
                            ) : installing && picked.has(p.path) && 'Waiting'}
                          </td>
                        </>
                      ) : (
                        <>
                          <td><button type="button" className="text-left font-medium" aria-pressed={selected?.path === p.path}>{p.title || '(no title)'}</button></td>
                          <td><Badge value={p.console} /></td>
                          <td>{kindOf(p)}</td>
                          <td>{p.title_id}</td>
                          <td>{p.ver}</td>
                          <td className="whitespace-nowrap">{bytes(p.size)}</td>
                          <td>{p.sys_ver}</td>
                          <td className={COLUMNS[7][2]}>{p.region}</td>
                        </>
                      )}
                    </tr>
                  )
                })}
              </tbody>
            </table>
          ) : (
            <Empty>{scanning ? 'Scanning…' : packages.length ? 'Nothing matches here.' : folders.length ? 'Press Scan to read your folders.' : 'Add your PS4 and PS5 package folders, or drop them here.'}</Empty>
          )}
        </div>

        <aside key={selected?.path} className={`overflow-auto ${mode === 'browse' ? '' : 'hidden xl:block'}`}>
          <Panel title="Details" actions={selected && (
            <>
              <Button size="small" onClick={() => reveal(selected.path)}>Show file</Button>
              {mode === 'browse' && (
                <Button
                  size="small"
                  variant="primary"
                  disabled={busy}
                  onClick={() => {
                    setPicked(new Set([selected.path]))
                    setMode('install')
                  }}
                >
                  Install…
                </Button>
              )}
            </>
          )}>
            {selected ? (
              <div className="space-y-4">
                {cover ? <img src={cover} alt="" className="mx-auto max-h-56 rounded-xl" /> : <Empty>No cover art</Empty>}
                <Facts
                  items={(
                    [
                      ['Title', selected.title], ['Console', selected.console], ['Type', selected.category], ['Title ID', selected.title_id],
                      ['Content ID', selected.content_id], ['Version', selected.version], ['App version', selected.app_ver], ['App type', selected.app_type],
                      ['Format', selected.format], ['Parental level', selected.parental_level], ['Firmware', selected.sys_ver], ['Region', selected.region],
                      ['Languages', selected.languages.replaceAll(',', ', ')], ['Size', bytes(selected.size)], ['Path', selected.path],
                    ] as [string, string][]
                  ).filter(([, value]) => value)}
                />
              </div>
            ) : (
              <Empty>Select a package to see its cover and details.</Empty>
            )}
          </Panel>
        </aside>
      </div>
    </div>
  )
}
