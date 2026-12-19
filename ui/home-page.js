import { badge, card, heading, icon, make, pill, quiet, row } from './elements.js'
import { devices, hostOf } from './host.js'
import { systemName } from './system-page.js'
import { ago } from './time-text.js'

const THIS_MAC = ''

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

const attentionFailed = (problem) => [{ urgent: true, title: 'Home is unavailable', detail: String(problem), action: '', page: 'home', kind: 'failed' }]

export function homePage({ go }) {
  const asking = new Set()
  const answers = new Map()
  let section
  let shown = ''
  let known = []

  const answered = () => known.filter((device) => answers.has(device.id))
  const items = () => answered().flatMap((device) => (answers.get(device.id).items ?? []).map((entry) => ({ ...entry, device })))

  function item(entry) {
    const [glyph, colour] = KIND_LOOKS[entry.kind] ?? ['alert', 'gray']
    const open = () => go(entry.page, entry.device.id)
    const node = make('div', 'row item')
    const main = make('button', 'item-main')
    main.type = 'button'
    const text = make('span', 'label', entry.title)
    text.append(make('small', null, entry.detail), make('small', 'action', entry.action))
    main.append(badge(glyph, colour), text)
    main.addEventListener('click', open)
    const onward = make('button', 'item-onward')
    onward.type = 'button'
    onward.tabIndex = -1
    onward.setAttribute('aria-hidden', 'true')
    onward.append(icon('chevron', 'chevron'))
    onward.addEventListener('click', open)
    if (known.length > 1) main.append(make('span', 'tag', entry.device.name))
    node.append(main)
    if (entry.url) node.append(pill('Advisory', () => hostOf(entry.device.id).openAdvisory(entry.url).catch(() => {})))
    node.append(onward)
    return node
  }

  function glance({ name, id }) {
    const { info, disk, jobs } = answers.get(id)
    const healthy = jobs.filter((job) => job.phase !== 'failed').length
    return [
      heading(known.length > 1 ? name : 'At a Glance'),
      card(
        row('System', info ? systemName(info) : 'Unknown'),
        row('Disk', disk?.space ? `${disk.space.free.text} free of ${disk.space.total.text}` : 'Unknown'),
        row('Jobs', jobs.length ? `${healthy} of ${jobs.length} healthy` : 'None set up'),
        row('Last apply', info?.configuration.applied ? ago(info.configuration.applied) : 'Unknown'),
      ),
    ]
  }

  function calm() {
    const rest = make('div', 'calm')
    rest.append(badge('check', 'green', 'badge large'), make('strong', null, 'Nothing needs your attention'), make('small', null, 'Failed jobs, updates, disk space and permissions appear here when they need you.'))
    return [rest, ...answered().filter((device) => answers.get(device.id).items).flatMap(glance)]
  }

  function draw() {
    const view = JSON.stringify([known.map((device) => device.id), [...answers]])
    if (view === shown) return
    shown = view
    const all = items()
    const urgent = all.filter((entry) => entry.urgent)
    const later = all.filter((entry) => !entry.urgent)
    const unreachable = answered().filter((device) => answers.get(device.id).problem)
    section.replaceChildren(
      ...(urgent.length ? [heading('Needs Attention'), card(...urgent.map(item))] : []),
      ...(later.length ? [heading(urgent.length ? 'When You Have Time' : 'Suggestions'), card(...later.map(item))] : []),
      ...(all.length ? [] : calm()),
      ...unreachable.map((device) => quiet(`${device.name} is not included: ${answers.get(device.id).problem}`)),
    )
  }

  async function ask({ id }) {
    if (asking.has(id)) return
    asking.add(id)
    const host = hostOf(id)
    try {
      const found = await host.actionItems()
      const [info, disk, jobs] = found.length ? [null, null, []] : await Promise.all([host.systemInfo().catch(() => null), host.diskUsage().catch(() => null), host.taskRows().catch(() => [])])
      answers.set(id, { items: found, info, disk, jobs: jobs.map(({ phase }) => ({ phase })) })
    } catch (problem) {
      answers.set(id, id === THIS_MAC ? { items: attentionFailed(problem), jobs: [] } : { problem: String(problem) })
    } finally {
      asking.delete(id)
    }
    draw()
  }

  return {
    id: 'home',
    title: 'Home',
    icon: 'home',
    colour: 'blue',
    keywords: 'attention actions problems failed updates vulnerabilities',
    every: 5000,
    urgentItems: () => items().filter((entry) => entry.urgent).length,
    mount(target) {
      section = target
    },
    async refresh() {
      known = await devices()
      for (const id of answers.keys()) if (!known.some((device) => device.id === id)) answers.delete(id)
      const [here, ...elsewhere] = known.map(ask)
      Promise.all(elsewhere).catch(() => {})
      await here
    },
  }
}
