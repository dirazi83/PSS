import { listen, save } from '../platform'
import { useEffect, useState } from 'react'
import { api, type LogEntry } from '../api'
import { Badge, Button, Empty, Loading, Panel, useAction, useShell, when, words } from '../ui'

const OPERATIONS = ['backup', 'verify_backup', 'discard_partial', 'create_working', 'reset_working', 'backport', 'overlay', 'snapshot', 'restore', 'recover', 'export_original', 'build', 'verify_package']

export default function Logs({ search, setSearch }: { search: string; setSearch: (text: string) => void }) {
  const { games } = useShell()
  const act = useAction()
  const [titleId, setTitleId] = useState('')
  const [operation, setOperation] = useState('')
  const [errorsOnly, setErrorsOnly] = useState(false)
  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <select aria-label="Filter by game" value={titleId} onChange={(e) => setTitleId(e.target.value)}>
          <option value="">All games</option>
          {[...new Set(games.map((g) => g.key))].map((k) => <option key={k}>{k}</option>)}
        </select>
        <select aria-label="Filter by operation" value={operation} onChange={(e) => setOperation(e.target.value)}>
          <option value="">All operations</option>
          {OPERATIONS.map((o) => <option key={o} value={o}>{words(o)}</option>)}
        </select>
        <input type="search" aria-label="Search logs" placeholder="Search messages" value={search} onChange={(e) => setSearch(e.target.value)} />
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={errorsOnly} onChange={(e) => setErrorsOnly(e.target.checked)} /> Errors and interruptions only
        </label>
        <Button
          onClick={async () => {
            const destination = await save({ title: 'Export diagnostics', defaultPath: 'ps5pkg-diagnostics.zip' })
            if (destination) act(() => api.exportDiagnostics(destination), 'Diagnostics exported. Review them before sharing.')
          }}
        >
          Export diagnostic ZIP…
        </Button>
      </div>
      <LogTable titleId={titleId} operation={operation} search={search} errorsOnly={errorsOnly} />
    </>
  )
}

/** Newest entries first; follows new log lines as they arrive. */
export function LogTable({ titleId = '', operation = '', search = '', errorsOnly = false }: { titleId?: string; operation?: string; search?: string; errorsOnly?: boolean }) {
  const { tick, notify } = useShell()
  const [entries, setEntries] = useState<LogEntry[]>()
  const [error, setError] = useState('')
  const [live, setLive] = useState(0)

  useEffect(() => {
    // Coalesce bursts of log lines into one reload.
    let timer: number | undefined
    const stop = listen('log', () => {
      if (timer === undefined) timer = window.setTimeout(() => ((timer = undefined), setLive((n) => n + 1)), 300)
    })
    return () => {
      window.clearTimeout(timer)
      stop.then((off) => off())
    }
  }, [])

  useEffect(() => {
    let current = true
    api.logs(titleId, operation, search, errorsOnly).then(
      (value) => current && (setEntries(value), setError('')),
      (reason) => current && setError(String(reason)),
    )
    return () => {
      current = false
    }
  }, [titleId, operation, search, errorsOnly, tick, live])

  const copy = () => {
    const text = (entries ?? [])
      .map((e) => [e.timestamp, e.title_id, e.operation_id, e.operation_type, e.status, e.message, e.source, e.destination].join('\t'))
      .reverse()
      .join('\n')
    navigator.clipboard.writeText(text).then(() => notify('Log copied'), (reason) => notify(String(reason), 'bad'))
  }

  return (
    <Panel title="Log" actions={<Button disabled={!entries?.length} onClick={copy}>Copy</Button>}>
      {!entries ? <Loading error={error} loading={!error} /> : !entries.length ? <Empty>No log entries.</Empty> : (
        <div className="max-h-[28rem] overflow-auto">
          <table>
            <thead><tr><th>Time</th><th>Game</th><th>Operation</th><th>Status</th><th>Message</th></tr></thead>
            <tbody>
              {entries.map((e, i) => (
                <tr key={i} title={`Source: ${e.source}\nDestination: ${e.destination}`}>
                  <td className="whitespace-nowrap">{when(e.timestamp)}</td><td>{e.title_id}</td>
                  <td className="whitespace-nowrap">{words(e.operation_type)}<div className="text-xs text-muted">{e.operation_id}</div></td>
                  <td><Badge value={e.status} /></td><td className="break-words">{e.message}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  )
}
