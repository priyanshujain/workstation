import { badge, card, heading, icon, make, pill, row } from './elements.js'
import { actionItems, diskUsage, openAdvisory, systemInfo } from './host.js'
import { allJobs } from './jobs.js'
import { ago } from './time-text.js'

const KIND_LOOKS = {
  failed: ['alert', 'red'],
  security: ['shield', 'red'],
  advisory: ['shield', 'orange'],
  matches: ['shield', 'gray'],
  skipped: ['alert', 'gray'],
  disk: ['disk', 'orange'],
  permission: ['lock', 'gray'],
  late: ['clock', 'orange'],
  update: ['updates', 'blue'],
}

let section
let go
let shown = ''
let urgentCount = 0

export const urgentItems = () => urgentCount

function item(entry) {
  const [glyph, colour] = KIND_LOOKS[entry.kind] ?? ['alert', 'gray']
  const node = make('div', 'row item')
  const main = make('button', 'item-main')
  main.type = 'button'
  const text = make('span', 'label', entry.title)
  text.append(make('small', null, entry.detail), make('small', 'action', entry.action))
  main.append(badge(glyph, colour), text)
  main.addEventListener('click', () => go(entry.page))
  const onward = make('button', 'item-onward')
  onward.type = 'button'
  onward.tabIndex = -1
  onward.setAttribute('aria-hidden', 'true')
  onward.append(icon('chevron', 'chevron'))
  onward.addEventListener('click', () => go(entry.page))
  node.append(main)
  if (entry.url) node.append(pill('Advisory', () => openAdvisory(entry.url).catch(() => {})))
  node.append(onward)
  return node
}

function calm(info, disk) {
  const rest = make('div', 'calm')
  rest.append(badge('check', 'green', 'badge large'), make('strong', null, 'Nothing needs your attention'), make('small', null, 'Failed jobs, updates, disk space and permissions appear here when they need you.'))
  const jobs = allJobs()
  const running = jobs.filter((job) => job.phase !== 'failed').length
  const summary = card(
    row('macOS', info?.macos ? `${info.macos} (${info.build})` : 'Unknown'),
    row('Disk', disk?.space ? `${disk.space.free.text} free of ${disk.space.total.text}` : 'Unknown'),
    row('Jobs', jobs.length ? `${running} of ${jobs.length} healthy` : 'None set up'),
    row('Last apply', info?.configuration.applied ? ago(info.configuration.applied) : 'Unknown'),
  )
  return [rest, heading('At a Glance'), summary]
}

export const homePage = {
  id: 'home',
  title: 'Home',
  icon: 'home',
  colour: 'blue',
  keywords: 'attention actions problems failed updates vulnerabilities',
  every: 5000,
  mount(target, navigate) {
    section = target
    go = navigate
  },
  async refresh() {
    const items = await actionItems().catch((problem) => [{ urgent: true, title: 'Home is unavailable', detail: String(problem), action: '', page: 'home', kind: 'failed' }])
    urgentCount = items.filter((entry) => entry.urgent).length
    const [info, disk] = items.length ? [] : await Promise.all([systemInfo().catch(() => null), diskUsage().catch(() => null)])
    const view = JSON.stringify([items, info?.macos, info?.configuration.applied, disk?.space, allJobs().map((job) => job.phase)])
    if (view === shown) return
    shown = view
    if (!items.length) {
      section.replaceChildren(...calm(info, disk))
      return
    }
    const urgent = items.filter((entry) => entry.urgent)
    const later = items.filter((entry) => !entry.urgent)
    section.replaceChildren(
      ...(urgent.length ? [heading('Needs Attention'), card(...urgent.map(item))] : []),
      ...(later.length ? [heading(urgent.length ? 'When You Have Time' : 'Suggestions'), card(...later.map(item))] : []),
    )
  },
}
