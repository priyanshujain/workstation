import { inventoryNow } from './app-declarations.js'
import { appImage } from './app-icons.js'
import { badge, card, code, heading, make, quiet } from './elements.js'
import { thisMac } from './host.js'
import { ago } from './time-text.js'

const OPEN_LIMIT = 30
const SHELLS = new Set(['sh', 'bash', 'zsh', 'fish', 'nu', 'dash', 'ksh', 'tcsh', 'login'])
const AGENT_LOOKS = { claude: ['claude', 'claude'], codex: ['codex', 'codex'] }
const GENERIC_AGENT = ['agent', 'indigo']

const programOf = (tab) => (tab.program ?? '').split('/').pop().replace(/^-/, '').toLowerCase()

const logo = (logos, app, points, className) => appImage(logos.get(app)?.host, logos.get(app)?.path, points, className, app)

async function logoOf(host, { app, bundle }) {
  if (bundle) return { host, path: bundle }
  const { apps } = await inventoryNow(thisMac).catch(() => ({ apps: [] }))
  return { host: thisMac, path: apps.find(({ name }) => name === app || name.startsWith(`${app} `))?.icon }
}

function tabIcon({ logos, agents }, tab, app) {
  const program = programOf(tab)
  if (!program) return logo(logos, app, 20, 'app-icon tab-icon')
  const agentLooks = agents.has(program) ? (AGENT_LOOKS[program] ?? GENERIC_AGENT) : null
  const [glyph, colour] = agentLooks ?? (SHELLS.has(program) ? ['terminal', 'shell'] : ['terminal', 'gray'])
  const node = badge(glyph, colour, 'badge tab-icon')
  node.title = program
  return node
}

function tabRow(context, tab, note, app) {
  const node = make('div', 'row tab')
  const label = make('span', 'label')
  label.append(make('span', 'title', tab.title || 'Untitled'), make('small', null, note))
  if (tab.resume) label.append(code(tab.resume))
  node.append(tabIcon(context, tab, app), label)
  return node
}

function groupHeading({ logos }, reading) {
  const title = heading(`${reading.app} Tabs`)
  title.prepend(logo(logos, reading.app, 16, 'app-icon heading-icon'))
  title.append(make('span', 'count', String(reading.tabs.length)))
  return title
}

function appGroup(context, reading) {
  const title = groupHeading(context, reading)
  if (reading.problem) return [title, card(quiet(reading.problem))]
  if (!reading.tabs.length) return [title, card(quiet('No open tabs.'))]
  const rows = reading.tabs.slice(0, OPEN_LIMIT).map((tab) => tabRow(context, tab, tab.place, reading.app))
  const more = reading.tabs.length > OPEN_LIMIT ? [quiet(`And ${reading.tabs.length - OPEN_LIMIT} more.`)] : []
  return [title, card(...rows), ...more]
}

function recentlyClosed(context, found) {
  if (found.closedProblem) return card(quiet(found.closedProblem))
  if (!found.closed.length) return card(quiet('Nothing closed in the last week.'))
  return card(...found.closed.map((tab) => tabRow(context, tab, `${tab.app}, closed ${ago(tab.closedAt)}`, tab.app)))
}

export const tabsExtras = ({ host }) => {
  let holder
  let shown = ''
  return {
    mount(target) {
      holder = target
      holder.append(heading('Open Tabs'), card(quiet('Reading open tabs…')))
    },
    async refresh() {
      const found = await host.openTabs()
      const view = JSON.stringify(found)
      if (view === shown) return
      shown = view
      const logos = new Map(await Promise.all(found.apps.map(async (reading) => [reading.app, await logoOf(host, reading)])))
      const context = { logos, agents: new Set(found.agents) }
      holder.replaceChildren(
        ...(found.problem ? [heading('Open Tabs'), card(quiet(found.problem))] : found.apps.flatMap((reading) => appGroup(context, reading))),
        heading('Recently Closed'),
        recentlyClosed(context, found),
      )
    },
  }
}
