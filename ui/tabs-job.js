import { appImage } from './app-icons.js'
import { badge, card, code, heading, make, quiet } from './elements.js'
import { openTabs } from './host.js'
import { ago } from './time-text.js'

const OPEN_LIMIT = 30
const SHELLS = new Set(['sh', 'bash', 'zsh', 'fish', 'nu', 'dash', 'ksh', 'tcsh', 'login'])
const AGENT_LOOKS = { claude: ['claude', 'claude'], codex: ['codex', 'codex'] }
const GENERIC_AGENT = ['agent', 'indigo']
let agents = new Set()

const programOf = (tab) => (tab.program ?? '').split('/').pop().replace(/^-/, '').toLowerCase()

function tabIcon(tab, bundle) {
  const program = programOf(tab)
  if (!program) return appImage(bundle, 20, 'app-icon tab-icon')
  const agentLooks = agents.has(program) ? (AGENT_LOOKS[program] ?? GENERIC_AGENT) : null
  const [glyph, colour] = agentLooks ?? (SHELLS.has(program) ? ['terminal', 'shell'] : ['terminal', 'gray'])
  const node = badge(glyph, colour, 'badge tab-icon')
  node.title = program
  return node
}

function tabRow(tab, note, bundle) {
  const node = make('div', 'row tab')
  const label = make('span', 'label')
  label.append(make('span', 'title', tab.title || 'Untitled'), make('small', null, note))
  if (tab.resume) label.append(code(tab.resume))
  node.append(tabIcon(tab, bundle), label)
  return node
}

function groupHeading(reading) {
  const title = heading(`${reading.app} Tabs`)
  title.prepend(appImage(reading.bundle, 16, 'app-icon heading-icon'))
  title.append(make('span', 'count', String(reading.tabs.length)))
  return title
}

function appGroup(reading) {
  const title = groupHeading(reading)
  if (reading.problem) return [title, card(quiet(reading.problem))]
  if (!reading.tabs.length) return [title, card(quiet('No open tabs.'))]
  const rows = reading.tabs.slice(0, OPEN_LIMIT).map((tab) => tabRow(tab, tab.place, reading.bundle))
  const more = reading.tabs.length > OPEN_LIMIT ? [quiet(`And ${reading.tabs.length - OPEN_LIMIT} more.`)] : []
  return [title, card(...rows), ...more]
}

function recentlyClosed(found) {
  if (found.closedProblem) return card(quiet(found.closedProblem))
  if (!found.closed.length) return card(quiet('Nothing closed in the last week.'))
  const bundles = new Map(found.apps.map((reading) => [reading.app, reading.bundle]))
  return card(...found.closed.map((tab) => tabRow(tab, `${tab.app}, closed ${ago(tab.closedAt)}`, bundles.get(tab.app))))
}

export const tabsExtras = () => {
  let holder
  let shown = ''
  return {
    mount(target) {
      holder = target
      holder.append(heading('Open Tabs'), card(quiet('Reading open tabs…')))
    },
    async refresh() {
      const found = await openTabs()
      const view = JSON.stringify(found)
      if (view === shown) return
      shown = view
      agents = new Set(found.agents)
      holder.replaceChildren(
        ...(found.problem ? [heading('Open Tabs'), card(quiet(found.problem))] : found.apps.flatMap(appGroup)),
        heading('Recently Closed'),
        recentlyClosed(found),
      )
    },
  }
}
