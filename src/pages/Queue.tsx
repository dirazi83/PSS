import { useState } from 'react'
import { api } from '../api'
import { Badge, Bar, Button, confirmAction, Empty, Loading, Notice, Panel, useAction, useLoad, useShell, when, words } from '../ui'
import { LogTable } from './Logs'

export default function Queue() {
  const { progress } = useShell()
  const act = useAction()
  const queue = useLoad(api.jobs, [])
  const [logFor, setLogFor] = useState<number>()
  if (!queue.data) return <Loading error={queue.error} loading={queue.loading} />
  const { paused, jobs } = queue.data
  const queued = jobs.filter((j) => j.status === 'queued').length
  return (
    <div className="space-y-4">
      {paused && (
        <Notice>
          The queue is paused{queued ? ` with ${queued} job(s) waiting` : ''}. Running jobs continue; no new ones start.
        </Notice>
      )}
      <Panel
        title="Jobs"
        actions={
          <>
            <Button tone={paused ? 'primary' : 'plain'} onClick={() => act(() => api.setPaused(!paused))}>{paused ? 'Resume queue' : 'Pause queue'}</Button>
            <Button
              tone="danger"
              disabled={!jobs.some((j) => ['queued', 'running'].includes(j.status))}
              onClick={async () => {
                if (await confirmAction('Cancel every queued job and stop the running ones? Work in progress is rolled back where possible.', 'Cancel all'))
                  act(api.cancelAllJobs, 'Cancelling')
              }}
            >
              Cancel all
            </Button>
            <Button onClick={() => act(api.clearHistory, 'History cleared')}>Clear finished</Button>
          </>
        }
      >
        {!jobs.length ? <Empty>No jobs.</Empty> : (
          <table>
            <thead><tr><th>#</th><th>Game</th><th>Operation</th><th>Status</th><th>Started</th><th>Finished</th><th></th></tr></thead>
            <tbody>
              {jobs.map((job) => (
                <tr key={job.id}>
                  <td>{job.id}</td><td>{job.key}</td><td>{words(job.kind)}</td>
                  <td className="min-w-48">
                    <Badge value={job.status} />
                    {job.status === 'running' && <div className="mt-1"><Bar done={progress[job.id]?.done ?? 0} total={progress[job.id]?.total ?? 0} /></div>}
                    {job.error && <div className="text-xs break-words text-bad">{job.error}</div>}
                  </td>
                  <td>{when(job.started_at)}</td><td>{when(job.finished_at)}</td>
                  <td>
                    <div className="flex justify-end gap-1">
                      {['queued', 'running'].includes(job.status) && <Button tone="danger" onClick={() => act(() => api.cancelJob(job.id))}>Cancel</Button>}
                      {['failed', 'cancelled', 'interrupted'].includes(job.status) && <Button onClick={() => act(() => api.retryJob(job.id), 'Queued again')}>Retry</Button>}
                      <Button onClick={() => setLogFor(job.id)}>Log</Button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
      {logFor !== undefined && <LogTable key={logFor} search={`job-${logFor}`} />}
    </div>
  )
}
