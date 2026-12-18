import { card, icon, make, quiet, setText } from './elements.js'
import { OUTCOME_WORDS, outcomeOf } from './jobs.js'
import { ago, span, when } from './time-text.js'

const STRIP_RUNS = 30
const SHORT_LIST = 8
const OUTCOME_ICONS = { succeeded: 'check', stopped: 'stop', failed: 'cross' }

const clock = new Intl.DateTimeFormat('en', { timeStyle: 'short' })
const dayName = new Intl.DateTimeFormat('en', { weekday: 'long', month: 'long', day: 'numeric' })
const relativeDay = new Intl.RelativeTimeFormat('en', { numeric: 'auto' })

const took = (entry) => Math.max(0, entry.finished - entry.started)

function dayOf(seconds) {
  const day = new Date(seconds * 1000)
  day.setHours(0, 0, 0, 0)
  return day
}

function dayLabel(day) {
  const today = dayOf(Date.now() / 1000)
  const daysAgo = Math.round((today - day) / 86400000)
  return daysAgo < 2 ? relativeDay.format(-daysAgo, 'day').replace(/^./, (first) => first.toUpperCase()) : dayName.format(day)
}

function byDay(runs) {
  const nodes = []
  let last = null
  for (const entry of runs) {
    const day = dayOf(entry.started)
    if (last === null || day.getTime() !== last) {
      nodes.push(make('div', 'run-day', dayLabel(day)))
      last = day.getTime()
    }
    nodes.push(runRow(entry))
  }
  return nodes
}

function strip(runs) {
  const shown = runs.slice(0, STRIP_RUNS).reverse()
  const longest = Math.max(1, ...shown.map(took))
  const node = make('div', 'run-strip')
  node.setAttribute('role', 'img')
  for (const entry of shown) {
    const bar = make('span', 'bar')
    const outcome = outcomeOf(entry)
    bar.dataset.outcome = outcome
    bar.style.height = `${30 + 70 * (Math.log1p(took(entry)) / Math.log1p(longest))}%`
    bar.title = `${OUTCOME_WORDS[outcome]}, ${when(entry.started)}, took ${span(took(entry))}`
    node.append(bar)
  }
  for (let index = shown.length; index < STRIP_RUNS; index += 1) node.append(make('span', 'bar empty'))
  const failed = shown.filter((entry) => outcomeOf(entry) === 'failed').length
  node.setAttribute('aria-label', `Last ${shown.length} runs, ${failed} failed`)
  return node
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b)
  return sorted[Math.floor(sorted.length / 2)]
}

function overview(runs, keepsRunning) {
  const recent = runs.slice(0, STRIP_RUNS)
  const failed = recent.filter((entry) => outcomeOf(entry) === 'failed').length
  const facts = make('div', 'run-facts')
  const result = make('span', failed ? 'bad' : null, failed ? `${failed} of ${recent.length} failed` : `All ${recent.length} succeeded`)
  if (recent.length === 1) setText(result, failed ? 'The only run failed' : 'The only run succeeded')
  const usual = recent.length === 1 ? (keepsRunning ? 'Ran for' : 'Took') : keepsRunning ? 'Usually runs for' : 'Usually takes'
  facts.append(result, make('span', 'muted', `${usual} ${span(median(recent.map(took)))}`))
  const axis = make('div', 'run-axis')
  axis.append(make('span', null, ago(recent.at(-1).started)), make('span', null, ago(recent[0].finished)))
  return [facts, strip(runs), axis]
}

function runRow(entry) {
  const outcome = outcomeOf(entry)
  const node = make('div', 'row run')
  node.dataset.outcome = outcome
  const label = make('span', 'label', clock.format(new Date(entry.started * 1000)))
  label.title = when(entry.started)
  if (entry.message && outcome === 'failed') label.append(make('small', 'message', entry.message))
  node.append(icon(OUTCOME_ICONS[outcome], 'outcome'), label, make('span', 'value duration', span(took(entry))), make('span', 'value', ago(entry.finished)))
  node.title = OUTCOME_WORDS[outcome]
  return node
}

export function runHistoryView() {
  const summary = card()
  summary.classList.add('padded', 'history')
  const toggle = make('button', 'inline-link more')
  toggle.type = 'button'
  const list = card()
  list.classList.add('run-list')
  const all = make('button', 'inline-link more')
  all.type = 'button'
  let open = false
  let everything = false
  let runs = []
  let keepsRunning = false

  function draw() {
    if (!runs.length) {
      summary.replaceChildren(quiet('No runs recorded yet.'))
      toggle.hidden = true
      list.hidden = true
      all.hidden = true
      return
    }
    summary.replaceChildren(...overview(runs, keepsRunning))
    toggle.hidden = false
    setText(toggle, open ? 'Hide Runs' : 'Show Runs')
    list.hidden = !open
    all.hidden = !open || runs.length <= SHORT_LIST
    setText(all, everything ? 'Show Fewer Runs' : `Show All ${runs.length} Runs`)
    if (open) list.replaceChildren(...byDay(everything ? runs : runs.slice(0, SHORT_LIST)))
  }

  all.addEventListener('click', () => {
    everything = !everything
    draw()
  })

  toggle.addEventListener('click', () => {
    open = !open
    draw()
  })

  return {
    nodes: [summary, toggle, list, all],
    show(found, job) {
      runs = found
      keepsRunning = Boolean(job?.keepsRunning)
      draw()
    },
    problem(text) {
      runs = []
      summary.replaceChildren(quiet(text))
      toggle.hidden = true
      list.hidden = true
      all.hidden = true
    },
  }
}
