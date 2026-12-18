import { backupExtras } from './backup-job.js'
import { displaysExtras } from './displays-job.js'
import { badge, card, code, heading, icon, link, make, quiet, row, setLabel, setText } from './elements.js'
import { runHistory } from './host.js'
import { OUTCOME_WORDS, jobNamed, openLog, outcomeOf, presentation, run } from './jobs.js'
import { tabsExtras } from './tabs-job.js'
import { ago, span, when } from './time-text.js'
import { updatesExtras } from './updates-job.js'

const SHORT_HISTORY = 3
const EXTRAS_EVERY_MS = 60000
const PLAIN_ARGUMENT = /^[\w@%+=:,./-]+$/

const quoted = (argument) => (PLAIN_ARGUMENT.test(argument) ? argument : `'${argument.replaceAll("'", `'\\''`)}'`)

export const JOB_LOOKS = {
  backup: ['backup', 'green'],
  cleanup: ['cleanup', 'orange'],
  clipboard: ['clipboard', 'cyan'],
  disk: ['gauge', 'teal'],
  displays: ['displays', 'purple'],
  'remote-docker': ['container', 'docker'],
  tabs: ['tabs', 'pink'],
  updates: ['updates', 'red'],
}

const EXTRAS = {
  backup: backupExtras,
  disk: (go) => ({
    mount(target) {
      target.append(heading('Measurement'), card(link('Disk usage', 'Open Disk', () => go('disk'))))
    },
  }),
  displays: displaysExtras,
  tabs: tabsExtras,
  updates: updatesExtras,
}

const looksOf = (name) => JOB_LOOKS[name] ?? ['job', 'gray']

function heroParts(name) {
  const node = make('div', 'card hero')
  const who = make('span', 'who')
  const title = make('strong')
  const status = make('small')
  who.append(title, status)
  const actions = make('span', 'actions')
  const log = make('button', 'pill', 'Show Log')
  log.type = 'button'
  log.addEventListener('click', () => openLog(name))
  const runButton = make('button', 'pill')
  runButton.type = 'button'
  runButton.addEventListener('click', () => run(name))
  actions.append(log, runButton)
  const [glyph, colour] = looksOf(name)
  node.append(badge(glyph, colour, 'badge large'), who, actions)
  const message = make('p', 'message')
  return { node, title, status, log, runButton, message }
}

const OUTCOME_ICONS = { succeeded: 'check', stopped: 'stop', failed: 'cross' }

function historyRow(entry) {
  const outcome = outcomeOf(entry)
  const node = make('div', 'row run')
  node.dataset.outcome = outcome
  const label = make('span', 'label', OUTCOME_WORDS[outcome])
  label.append(make('small', null, `${when(entry.started)}, took ${span(Math.max(0, entry.finished - entry.started))}`))
  if (entry.message && outcome === 'failed') label.append(make('small', 'message', entry.message))
  node.append(icon(OUTCOME_ICONS[outcome], 'outcome'), label, make('span', 'value', ago(entry.finished)))
  return node
}

export function jobPage(name, go) {
  let hero
  let historyCard
  let historyFoot
  let extras
  let holder
  let schedule = ''
  let moment = ''
  let extrasMoment = ''
  let extrasAt = 0
  let showAll = false
  let runs = []

  function drawHistory() {
    if (!runs.length) {
      historyCard.replaceChildren(quiet('No runs recorded yet.'))
      historyFoot.hidden = true
      return
    }
    historyCard.replaceChildren(...(showAll ? runs : runs.slice(0, SHORT_HISTORY)).map(historyRow))
    historyFoot.hidden = runs.length <= SHORT_HISTORY
    setText(historyFoot, showAll ? 'Show Fewer' : `Show All ${runs.length} Runs`)
  }

  async function loadHistory() {
    try {
      runs = await runHistory(name)
    } catch (problem) {
      runs = []
      historyCard.replaceChildren(quiet(String(problem)))
      return
    }
    drawHistory()
  }

  function drawHeader(job) {
    const view = presentation(job)
    setText(hero.title, job.title)
    setText(hero.status, view.status)
    hero.node.dataset.phase = view.phase
    setText(hero.runButton, view.runLabel)
    hero.runButton.disabled = !view.canRun
    setLabel(hero.runButton, view.canRun ? `${view.runLabel} ${job.title}` : `${job.title} is already running`)
    hero.log.disabled = !job.hasLog
    setLabel(hero.log, job.hasLog ? `Show the ${job.title} log` : `${job.title} has no log yet`)
    hero.message.hidden = !view.message
    setText(hero.message, view.message ?? '')
    const plan = JSON.stringify([job.schedule, job.command])
    if (plan !== schedule) {
      schedule = plan
      hero.scheduleCard.replaceChildren(row('Runs', job.schedule), row('Command', code(job.command.map(quoted).join(' '))))
    }
  }

  return {
    id: `job-${name}`,
    every: 5000,
    mount(section) {
      hero = heroParts(name)
      hero.scheduleCard = card()
      historyCard = card()
      historyCard.classList.add('history')
      historyFoot = make('button', 'inline-link more')
      historyFoot.type = 'button'
      historyFoot.hidden = true
      historyFoot.addEventListener('click', () => {
        showAll = !showAll
        drawHistory()
      })
      section.append(hero.node, hero.message, heading('Schedule'), hero.scheduleCard, heading('History'), historyCard, historyFoot)
      const extra = EXTRAS[name]?.(go)
      if (extra) {
        holder = make('div', 'extras')
        section.append(holder)
        extra.mount(holder)
        extras = extra
      }
    },
    async refresh() {
      const job = jobNamed(name)
      if (!job) return
      drawHeader(job)
      const now = `${job.phase} ${job.since}`
      if (now !== moment) {
        moment = now
        await loadHistory()
      }
      try {
        if (extras?.refresh && (extrasMoment !== moment || Date.now() - extrasAt >= EXTRAS_EVERY_MS)) {
          extrasMoment = moment
          extrasAt = Date.now()
          await extras.refresh(job, runs)
        }
      } catch (problem) {
        holder.replaceChildren(quiet(String(problem)))
      }
    },
    onJobsChange() {
      const job = jobNamed(name)
      if (job) drawHeader(job)
    },
  }
}
