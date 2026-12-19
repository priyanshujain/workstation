const LONGEST_START_MS = 15000
const STOPPED = 'Stopped by Workstation'

export const OUTCOME_WORDS = { succeeded: 'Succeeded', stopped: 'Stopped', failed: 'Failed' }

export function outcomeOf(entry) {
  if (entry.message === STOPPED) return 'stopped'
  return entry.success ? 'succeeded' : 'failed'
}

const moment = (job) => `${job.phase} ${job.since}`
const isFinished = (job) => job.phase === 'succeeded' || job.phase === 'failed'

export function jobsOf(host) {
  const starting = new Map()
  const actionProblems = new Map()
  let latest = []
  let readProblem = null
  let listener = () => {}

  const named = (name) => latest.find((job) => job.name === name)

  function presentation(job) {
    const isStarting = starting.has(job.name)
    const phase = isStarting ? 'starting' : job.phase
    return {
      phase,
      status: isStarting ? (job.keepsRunning ? 'Restarting…' : 'Starting…') : job.status,
      canRun: !isStarting && (job.keepsRunning || job.phase !== 'running'),
      runLabel: job.keepsRunning ? 'Restart' : 'Run Now',
      message: actionProblems.get(job.name) ?? (isStarting ? null : job.message),
    }
  }

  async function attempt(name, action) {
    actionProblems.delete(name)
    try {
      await action()
    } catch (problem) {
      actionProblems.set(name, String(problem))
    }
    listener()
  }

  function run(name) {
    const job = named(name)
    if (!job || !presentation(job).canRun) return
    starting.set(name, { from: moment(job), at: Date.now() })
    listener()
    attempt(name, () =>
      host.runTask(name).catch((problem) => {
        starting.delete(name)
        throw problem
      }),
    )
  }

  function settleStarts() {
    for (const [name, start] of starting) {
      const job = named(name)
      if (!job || moment(job) !== start.from || Date.now() - start.at > LONGEST_START_MS) starting.delete(name)
    }
  }

  let reading = null
  const refresh = () => (reading ??= read().finally(() => (reading = null)))

  async function read() {
    const before = JSON.stringify(latest) + readProblem
    try {
      latest = await host.taskRows()
      readProblem = null
    } catch (problem) {
      latest = []
      readProblem = String(problem)
    }
    latest.sort((a, b) => a.title.localeCompare(b.title))
    const startsBefore = starting.size
    settleStarts()
    if (before !== JSON.stringify(latest) + readProblem || startsBefore !== starting.size) listener()
  }

  return {
    all: () => latest,
    problem: () => readProblem,
    named,
    finishedMoments: () => latest.filter(isFinished).map(moment).join(),
    onChange: (heard) => (listener = heard),
    presentation,
    run,
    openLog: (name) => attempt(name, () => host.showLog(name)),
    refresh,
  }
}
