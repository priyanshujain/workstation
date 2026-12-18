import { badge, card, code, heading, make, pill, row } from './elements.js'
import { openFullDiskAccess, systemInfo } from './host.js'
import { ago, nowSeconds, span, when } from './time-text.js'

const GIB = 1024 ** 3

let section
let shown = ''

const unknown = (value) => value || 'Unknown'

function hero(info) {
  const node = make('div', 'card hero')
  const who = make('span', 'who')
  who.append(make('strong', null, unknown(info.model ?? info.modelIdentifier)), make('small', null, info.macos ? `macOS ${info.macos}` : 'macOS'))
  node.append(badge('system', 'gray', 'badge large'), who)
  return node
}

function access(info) {
  if (info.fullDiskAccess) return row('Full Disk Access', 'On')
  const node = row('Full Disk Access', null, 'Off. Disk measurement and backups skip protected folders.')
  node.append(pill('Open Privacy & Security…', () => openFullDiskAccess().catch(() => {})))
  return node
}

function configuration(found) {
  if (!found.found) return card(row('Flake', code(found.path), 'No flake.nix here'))
  const commit = found.commit ? row('Commit', make('span', 'value mono', found.commit), found.subject) : row('Commit', 'Unknown')
  const changes = found.dirty === null ? 'Unknown' : found.dirty ? 'Uncommitted changes' : 'Clean'
  const changesRow = row('Working tree', changes)
  if (found.dirty) changesRow.lastChild.classList.add('warning')
  return card(
    row('Flake', code(found.path)),
    commit,
    changesRow,
    row('Last apply', found.applied ? `${when(found.applied)}, ${ago(found.applied)}` : 'Unknown'),
  )
}

function render(info) {
  section.replaceChildren(
    hero(info),
    heading('Hardware'),
    card(
      row('Chip', unknown(info.chip)),
      row('Memory', info.memory ? `${Math.round(info.memory / GIB)} GB` : 'Unknown'),
      row('Model identifier', unknown(info.modelIdentifier)),
    ),
    heading('Software'),
    card(
      row('macOS', info.macos ? `${info.macos} (${info.build})` : 'Unknown'),
      row('Name', unknown(info.hostname)),
      row('Uptime', info.booted ? span(nowSeconds() - info.booted) : 'Unknown'),
    ),
    heading('Workstation'),
    card(row('App', unknown(info.appVersion)), row('wsctl', info.wsctlVersion ?? 'Not found next to the app'), access(info)),
    heading('Configuration'),
    configuration(info.configuration),
  )
}

export const systemPage = {
  id: 'system',
  title: 'System',
  icon: 'system',
  colour: 'gray',
  keywords: 'macos version model chip memory uptime hostname flake commit apply wsctl full disk access permission',
  every: 30000,
  mount(target) {
    section = target
  },
  async refresh() {
    const info = await systemInfo()
    const view = JSON.stringify({ ...info, booted: Math.floor((nowSeconds() - info.booted) / 60) })
    if (view !== shown) {
      shown = view
      render(info)
    }
  },
}
