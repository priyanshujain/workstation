import { runTask, showLog, taskRows } from './host.js'

const LONGEST_START_MS = 15000
const STOPPED = 'Stopped by Workstation'

export const OUTCOME_WORDS = { succeeded: 'Succeeded', stopped: 'Stopped', failed: 'Failed' }

export function outcomeOf(entry) {
  if (entry.message === STOPPED) return 'stopped'
  return entry.success ? 'succeeded' : 'failed'
}

const starting = new Map()
const actionProblems = new Map()
const listeners = new Set()
let latest = []
let readProblem = null

const moment = (job) => `${job.phase} ${job.since}`
const isFinished = (job) => job.phase === 'succeeded' || job.phase === 'failed'

export const allJobs = () => latest
export const jobsProblem = () => readProblem
export const jobNamed = (name) => latest.find((job) => job.name === name)
export const finishedMoments = () => latest.filter(isFinished).map(moment).join()

export function onJobsChange(listener) {
  listeners.add(listener)
}

const announce = () => listeners.forEach((listener) => listener())

export function presentation(job) {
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
  announce()
}

export function run(name) {
  const job = jobNamed(name)
  if (!job || !presentation(job).canRun) return
  starting.set(name, { from: moment(job), at: Date.now() })
  announce()
  attempt(name, () =>
    runTask(name).catch((problem) => {
      starting.delete(name)
      throw problem
    }),
  )
}

export const openLog = (name) => attempt(name, () => showLog(name))

function settleStarts() {
  for (const [name, start] of starting) {
    const job = jobNamed(name)
    if (!job || moment(job) !== start.from || Date.now() - start.at > LONGEST_START_MS) starting.delete(name)
  }
}

export async function refreshJobs() {
  const before = JSON.stringify(latest) + readProblem
  try {
    latest = await taskRows()
    readProblem = null
  } catch (problem) {
    latest = []
    readProblem = String(problem)
  }
  latest.sort((a, b) => a.title.localeCompare(b.title))
  const startsBefore = starting.size
  settleStarts()
  if (before !== JSON.stringify(latest) + readProblem || startsBefore !== starting.size) announce()
}
