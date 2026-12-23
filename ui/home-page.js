import { badge, card, heading, icon, make, pill } from './elements.js'
import { devices, hostOf } from './host.js'
import { systemName } from './system-page.js'
import { ago, nowSeconds } from './time-text.js'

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
  waste: ['resources', 'indigo'],
}

const JOB_PROBLEMS = ['failed', 'permission', 'late']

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

  function state(device) {
    const answer = answers.get(device.id)
    if (!answer) return ['waiting', 'Connecting…']
    if (answer.problem) return ['bad', answer.problem]
    const urgent = (answer.items ?? []).filter((entry) => entry.urgent).length
    if (urgent) return ['bad', urgent === 1 ? '1 thing needs attention' : `${urgent} things need attention`]
    return ['good', 'Nothing urgent']
  }

  function machine(device) {
    const { info, disk, jobs = [], items: found = [] } = answers.get(device.id) ?? {}
    const [mood, words] = state(device)
    const node = make('button', 'card machine')
    node.type = 'button'
    node.dataset.mood = mood
    const head = make('span', 'machine-head')
    const name = make('span', 'label', device.name)
    name.append(make('small', null, info ? systemName(info) : 'Not connected'))
    head.append(badge('system', 'gray', 'badge medium'), name, icon('chevron', 'chevron'))
    node.append(head, make('span', 'mood', words))
    if (disk?.space) {
      const { used, free, total } = disk.space
      const bar = make('span', 'disk-bar')
      const full = make('span')
      full.dataset.slot = free.bytes * 10 < total.bytes ? 'full' : '1'
      full.style.flexGrow = used.bytes
      const rest = make('span')
      rest.dataset.slot = 'free'
      rest.style.flexGrow = free.bytes
      bar.append(full, rest)
      node.append(bar, make('small', null, `${free.text} free of ${total.text}`))
    }
    if (jobs.length) {
      const troubled = jobs.filter(({ name }) => found.some((entry) => entry.page === `job-${name}` && JOB_PROBLEMS.includes(entry.kind))).length
      node.append(make('small', troubled ? 'warning' : null, troubled ? `${troubled} of ${jobs.length} jobs need attention` : `All ${jobs.length} jobs healthy`))
    }
    if (info?.configuration.applied) node.append(make('small', null, `Last apply ${ago(info.configuration.applied)}`))
    if (info?.updatesChecked) node.append(make('small', null, `Updates checked ${ago(info.updatesChecked)}`))
    node.addEventListener('click', () => go('system', device.id))
    return node
  }

  function machines() {
    const grid = make('div', 'machines')
    grid.append(...known.map(machine))
    return grid
  }

  function calm() {
    const rest = make('div', 'calm')
    rest.append(badge('check', 'green', 'badge large'), make('strong', null, 'Nothing needs your attention'), make('small', null, 'Failed jobs, updates, disk space and permissions appear here when they need you.'))
    return rest
  }

  function draw() {
    const view = JSON.stringify([known.map((device) => device.id), [...answers], Math.floor(nowSeconds() / 60)])
    if (view === shown) return
    shown = view
    const all = items()
    const urgent = all.filter((entry) => entry.urgent)
    const later = all.filter((entry) => !entry.urgent)
    section.replaceChildren(
      machines(),
      ...(urgent.length ? [heading('Needs Attention'), card(...urgent.map(item))] : []),
      ...(later.length ? [heading(urgent.length ? 'When You Have Time' : 'Suggestions'), card(...later.map(item))] : []),
      ...(all.length || answered().length < known.length ? [] : [calm()]),
    )
  }

  async function ask({ id }) {
    if (asking.has(id)) return
    asking.add(id)
    const host = hostOf(id)
    try {
      const found = await host.actionItems()
      const [info, disk, jobs] = await Promise.all([host.systemInfo().catch(() => null), host.diskUsage().catch(() => null), host.taskRows().catch(() => [])])
      answers.set(id, { items: found, info, disk, jobs: jobs.map(({ name }) => ({ name })) })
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
      draw()
      const [here, ...elsewhere] = known.map(ask)
      Promise.all(elsewhere).catch(() => {})
      await here
    },
  }
}
