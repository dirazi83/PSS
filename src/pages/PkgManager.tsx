import { useEffect, useMemo, useState } from 'react'
import { Button, SearchField, SegmentedControl, TextField } from 'open-glass-ui'
import { studio, type Pkg } from '../studio'
import { bytes, Empty, Facts, Panel, pickFolder, reveal, useDrop, useScan, useShell } from '../ui'

const TABS = ['Game', 'Update', 'DLC'] as const
type Tab = (typeof TABS)[number]
/** Packages with an unknown category are listed with the games. */
const tabOf = (pkg: Pkg): Tab => (pkg.category === 'Update' || pkg.category === 'DLC' ? pkg.category : 'Game')

const COLUMNS: [keyof Pkg, string][] = [
  ['title', 'Title'], ['title_id', 'Title ID'], ['ver', 'Version'], ['size', 'Size'], ['region', 'Region'], ['sys_ver', 'Firmware'],
]

export default function PkgManager() {
  const { notify } = useShell()
  const [folder, setFolder] = useState('')
  const [tab, setTab] = useState<Tab>('Game')
  const [search, setSearch] = useState('')
  const [sort, setSort] = useState<{ by: keyof Pkg; down: boolean }>({ by: 'title', down: false })
  const [selectedPath, setSelected] = useState<string>()
  const [cover, setCover] = useState<string | null>(null)
  const { packages, scanning, found, scan, stop } = useScan()
  const selected = packages.find((p) => p.path === selectedPath)

  useEffect(() => {
    studio.config('ps4').then((c) => setFolder(typeof c.folder === 'string' ? c.folder : ''), (e) => notify(String(e), 'bad'))
  }, [notify])

  useEffect(() => {
    const onRenamed = (e: Event) => setSelected((path) => (path && (e as CustomEvent<Map<string, string>>).detail.get(path)) ?? path)
    window.addEventListener('pkg-renamed', onRenamed)
    return () => window.removeEventListener('pkg-renamed', onRenamed)
  }, [])

  const start = (path: string) => {
    setFolder(path)
    setSelected(undefined)
    studio.saveConfig('ps4', { folder: path }).catch((e) => notify(String(e), 'bad'))
    scan([path])
  }
  useDrop('pkg', (paths) => start(paths[0]))

  useEffect(() => {
    let current = true
    setCover(null)
    if (selected) studio.cover(selected.path).then((src) => current && setCover(src), () => {})
    return () => {
      current = false
    }
  }, [selected?.path])

  const rows = useMemo(() => {
    const text = search.trim().toLowerCase()
    const { by, down } = sort
    return packages
      .filter((p) => tabOf(p) === tab && (!text || [p.title, p.title_id, p.content_id, p.region, p.path].some((v) => v.toLowerCase().includes(text))))
      .sort((a, b) => {
        const [x, y] = [a[by], b[by]]
        const order = typeof x === 'number' ? x - (y as number) : x.localeCompare(y as string, undefined, { numeric: true })
        return down ? -order : order
      })
  }, [packages, tab, search, sort])

  return (
    <div className="space-y-4">
      <form
        className="flex flex-wrap items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          if (folder.trim()) start(folder.trim())
        }}
      >
        <div className="min-w-64 flex-1">
          <TextField label="Package folder" value={folder} placeholder="Folder that holds your .pkg files" onChange={(e) => setFolder(e.currentTarget.value)} />
        </div>
        <Button onClick={async () => {
          const chosen = await pickFolder('Choose a folder of .pkg files')
          if (chosen) start(chosen)
        }}>
          Browse
        </Button>
        {scanning ? (
          <Button variant="danger" onClick={stop}>Stop · {found} found</Button>
        ) : (
          <Button type="submit" variant="primary" disabled={!folder.trim()}>Scan</Button>
        )}
      </form>

      <div className="flex flex-wrap items-center gap-3">
        <SegmentedControl
          aria-label="Package type"
          value={tab}
          onValueChange={setTab}
          items={TABS.map((value) => ({ value, label: `${value === 'DLC' ? value : `${value}s`} (${packages.filter((p) => tabOf(p) === value).length})` }))}
        />
        <div className="min-w-56 flex-1">
          <SearchField label="Filter packages" value={search} onValueChange={setSearch} placeholder="Filter by title, ID, region or path" />
        </div>
      </div>

      <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <Panel>
          {rows.length ? (
            <div className="overflow-x-auto">
              <table>
                <thead>
                  <tr>
                    {COLUMNS.map(([key, label]) => (
                      <th key={key} aria-sort={sort.by === key ? (sort.down ? 'descending' : 'ascending') : undefined}>
                        <button type="button" className="whitespace-nowrap hover:text-ink" onClick={() => setSort({ by: key, down: sort.by === key && !sort.down })}>
                          {label} {sort.by === key && (sort.down ? '↓' : '↑')}
                        </button>
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {rows.map((p) => (
                    <tr key={p.path} onClick={() => setSelected(p.path)} className={`cursor-pointer ${selected?.path === p.path ? 'bg-raised' : 'hover:bg-raised/60'}`}>
                      <td>
                        <button type="button" className="text-left font-medium" aria-pressed={selected?.path === p.path}>{p.title || '(no title)'}</button>
                      </td>
                      <td>{p.title_id}</td>
                      <td>{p.ver}</td>
                      <td className="whitespace-nowrap">{bytes(p.size)}</td>
                      <td>{p.region}</td>
                      <td>{p.sys_ver}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <Empty>{scanning ? 'Scanning…' : packages.length ? 'Nothing matches here.' : 'Choose a folder and press Scan, or drop a folder here.'}</Empty>
          )}
        </Panel>

        <Panel title="Details" actions={selected && <Button size="small" onClick={() => reveal(selected.path)}>Show file</Button>}>
          {selected ? (
            <div className="space-y-4">
              {cover ? <img src={cover} alt="" className="mx-auto max-h-56 rounded-xl" /> : <Empty>No cover art</Empty>}
              <Facts
                items={(
                  [
                    ['Title', selected.title], ['Title ID', selected.title_id], ['Content ID', selected.content_id], ['Type', selected.category],
                    ['Version', selected.version], ['App version', selected.app_ver], ['App type', selected.app_type], ['Format', selected.format],
                    ['Parental level', selected.parental_level], ['Firmware', selected.sys_ver], ['Region', selected.region],
                    ['Languages', selected.languages.replaceAll(',', ', ')], ['Size', bytes(selected.size)], ['Path', selected.path],
                  ] as [string, string][]
                ).filter(([, value]) => value)}
              />
            </div>
          ) : (
            <Empty>Select a package to see its cover and details.</Empty>
          )}
        </Panel>
      </div>
    </div>
  )
}
