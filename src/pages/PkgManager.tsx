import { useEffect, useMemo, useRef, useState } from 'react'
import { Button, SearchField, SegmentedControl, TextField } from 'open-glass-ui'
import { open, save } from '../platform'
import { studio, type Pkg, type Planned } from '../studio'
import { Badge, bytes, confirmAction, Empty, Facts, Notice, Panel, pickFolder, reveal, useDrop, useScan, useShell } from '../ui'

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

  const [renaming, setRenaming] = useState(false)
  const [template, setTemplate] = useState(PRESETS[0])
  const [dashes, setDashes] = useState(false)
  const [plan, setPlan] = useState<Map<string, Planned>>(new Map())
  const [skip, setSkip] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  const field = useRef<HTMLInputElement>(null)

  useEffect(() => {
    studio.config('ps4').then(
      (c) => setFolders(Array.isArray(c.folders) ? (c.folders as string[]) : typeof c.folder === 'string' && c.folder ? [c.folder] : []),
      (e) => notify(String(e), 'bad'),
    )
  }, [notify])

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
        <Button aria-pressed={renaming} disabled={!packages.length || busy} onClick={() => setRenaming(!renaming)}>{renaming ? 'Done renaming' : 'Rename files…'}</Button>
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

      {/* The list and the details scroll separately, so the details stay in view. */}
      <div className={`grid min-h-0 flex-1 gap-4 xl:grid-cols-[minmax(0,1fr)_20rem] ${renaming ? '' : 'grid-cols-[minmax(0,1fr)_16rem]'}`}>
        <div className="overflow-auto rounded-[14px] border border-line px-2 pb-2">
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
                  return (
                    <tr key={p.path} onClick={() => setSelected(p.path)} data-selected={selected?.path === p.path || undefined}>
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

        <aside key={selected?.path} className={`overflow-auto ${renaming ? 'hidden xl:block' : ''}`}>
          <Panel title="Details" actions={selected && <Button size="small" onClick={() => reveal(selected.path)}>Show file</Button>}>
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
