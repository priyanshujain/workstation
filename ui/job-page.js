import { backupExtras } from './backup-job.js'
import { displaysExtras } from './displays-job.js'
import { badge, card, code, heading, link, make, quiet, row, setLabel, setText } from './elements.js'
import { runHistory } from './host.js'
import { jobNamed, openLog, presentation, run } from './jobs.js'
import { runHistoryView } from './run-history.js'
import { tabsExtras } from './tabs-job.js'
import { updatesExtras } from './updates-job.js'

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
  const description = make('span', 'description')
  const status = make('small', 'status')
  who.append(title, description, status)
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
  return { node, title, description, status, log, runButton, message }
}

export function jobPage(name, go) {
  let hero
  let history
  let extras
  let holder
  let schedule = ''
  let moment = ''
  let extrasMoment = ''
  let extrasAt = 0
  let runs = []

  async function loadHistory() {
    try {
      runs = await runHistory(name)
      history.show(runs, jobNamed(name))
    } catch (problem) {
      runs = []
      history.problem(String(problem))
    }
  }

  function drawHeader(job) {
    const view = presentation(job)
    setText(hero.title, job.title)
    setText(hero.status, view.status)
    setText(hero.description, job.description ?? '')
    hero.description.hidden = !job.description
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
      history = runHistoryView()
      section.append(hero.node, hero.message, heading('Schedule'), hero.scheduleCard, heading('History'), ...history.nodes)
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
