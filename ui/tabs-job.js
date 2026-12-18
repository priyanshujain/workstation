import { card, code, heading, make, quiet } from './elements.js'
import { openTabs } from './host.js'
import { ago } from './time-text.js'

const OPEN_LIMIT = 30

function tabRow(tab, note) {
  const node = make('div', 'row tab')
  const label = make('span', 'label', tab.title || 'Untitled')
  label.append(make('small', null, note))
  if (tab.resume) label.append(code(tab.resume))
  node.append(label)
  return node
}

function appGroup(reading) {
  const title = heading(`${reading.app} Tabs`)
  title.append(make('span', 'count', String(reading.tabs.length)))
  if (reading.problem) return [title, card(quiet(reading.problem))]
  if (!reading.tabs.length) return [title, card(quiet('No open tabs.'))]
  const rows = reading.tabs.slice(0, OPEN_LIMIT).map((tab) => tabRow(tab, tab.place))
  const more = reading.tabs.length > OPEN_LIMIT ? [quiet(`And ${reading.tabs.length - OPEN_LIMIT} more.`)] : []
  return [title, card(...rows), ...more]
}

function recentlyClosed(found) {
  if (found.closedProblem) return card(quiet(found.closedProblem))
  if (!found.closed.length) return card(quiet('Nothing closed in the last week.'))
  return card(...found.closed.map((tab) => tabRow(tab, `${tab.app}, closed ${ago(tab.closedAt)}`)))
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
      holder.replaceChildren(
        ...(found.problem ? [heading('Open Tabs'), card(quiet(found.problem))] : found.apps.flatMap(appGroup)),
        heading('Recently Closed'),
        recentlyClosed(found),
      )
    },
  }
}
