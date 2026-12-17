import { element, fromTemplate, setIcon, setLabel, setText } from './elements.js'
import { openFullDiskAccess, runTask, showLog, taskRows } from './host.js'

const LONGEST_START_MS = 15000

const list = element('task-list')
const note = element('tasks-note')
const rows = new Map()
const starting = new Map()
const problems = new Map()
let latest = []

const taskNamed = (name) => latest.find((task) => task.name === name)
const moment = (task) => `${task.phase} ${task.since}`
const canRun = (task) => !starting.has(task.name) && (task.keepsRunning || task.phase !== 'running')
const isFinished = (task) => task.phase === 'succeeded' || task.phase === 'failed'

async function attempt(name, action) {
  problems.delete(name)
  try {
    await action()
  } catch (problem) {
    problems.set(name, String(problem))
  }
  redraw()
}

function run(name) {
  const task = taskNamed(name)
  if (!task || !canRun(task)) return
  starting.set(name, { from: moment(task), at: Date.now() })
  attempt(name, () =>
    runTask(name).catch((problem) => {
      starting.delete(name)
      throw problem
    }),
  )
  redraw()
}

function createRow(name) {
  const row = fromTemplate('task-row')
  setIcon(row.querySelector('.disc'), element(`icon-${name}`) ? name : 'task')
  row.querySelector('.run').addEventListener('click', () => run(name))
  row.querySelector('.log').addEventListener('click', () => {
    if (taskNamed(name)?.hasLog) attempt(name, () => showLog(name))
  })
  row.querySelector('.settings').addEventListener('click', () => attempt(name, openFullDiskAccess))
  return row
}

function updateRow(row, task) {
  const isStarting = starting.has(task.name)
  const message = problems.get(task.name) ?? (isStarting ? null : task.message)
  const runButton = row.querySelector('.run')
  const logButton = row.querySelector('.log')
  const runLabel = task.keepsRunning ? `Restart ${task.title}` : `Run ${task.title} now`

  row.dataset.phase = isStarting ? 'starting' : task.phase
  setText(row.querySelector('.title'), task.title)
  setText(row.querySelector('.status'), isStarting ? (task.keepsRunning ? 'Restarting…' : 'Starting…') : task.status)

  setIcon(runButton, task.keepsRunning ? 'restart' : 'run')
  setLabel(runButton, canRun(task) ? runLabel : `${task.title} is already running`)
  runButton.setAttribute('aria-disabled', !canRun(task))
  setLabel(logButton, task.hasLog ? `Show the ${task.title} log` : `${task.title} has no log yet`)
  logButton.setAttribute('aria-disabled', !task.hasLog)

  const messageNode = row.querySelector('.message')
  messageNode.hidden = !message
  setText(messageNode, message ?? '')
  row.querySelector('.settings').hidden = isStarting || !task.needsFullDiskAccess
}

function place(nodes) {
  if (nodes.length === list.children.length && nodes.every((node, index) => list.children[index] === node)) return
  const focused = document.activeElement
  list.replaceChildren(...nodes)
  if (list.contains(focused)) focused.focus()
}

function redraw() {
  for (const task of latest) {
    if (!rows.has(task.name)) rows.set(task.name, createRow(task.name))
    updateRow(rows.get(task.name), task)
  }
  const failedFirst = [...latest].sort((a, b) => (b.phase === 'failed') - (a.phase === 'failed'))
  place(failedFirst.map((task) => rows.get(task.name)))
  list.hidden = latest.length === 0
}

function settleStarts() {
  for (const [name, start] of starting) {
    const task = taskNamed(name)
    if (!task || moment(task) !== start.from || Date.now() - start.at > LONGEST_START_MS) starting.delete(name)
  }
}

export async function refreshTasks() {
  try {
    latest = await taskRows()
    setText(note, 'No background tasks are set up.')
  } catch (problem) {
    latest = []
    setText(note, String(problem))
  }
  note.hidden = latest.length > 0
  settleStarts()
  redraw()
  return latest.filter(isFinished).map(moment).join()
}

export function focusTask(name) {
  rows.get(name)?.scrollIntoView({ block: 'nearest' })
  rows.get(name)?.focus()
}
