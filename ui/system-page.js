import { badge, card, code, heading, make, pill, row } from './elements.js'
import { openFullDiskAccess, thisMac } from './host.js'
import { ago, nowSeconds, span, when } from './time-text.js'

const GIB = 1024 ** 3

const unknown = (value) => value || 'Unknown'

export const systemName = (info) => [info.system, info.version].filter(Boolean).join(' ')

function hero(info) {
  const node = make('div', 'card hero')
  const who = make('span', 'who')
  who.append(make('strong', null, unknown(info.model ?? info.modelIdentifier)), make('small', null, systemName(info)))
  node.append(badge('system', 'gray', 'badge large'), who)
  return node
}

function access(info, host) {
  if (info.fullDiskAccess === null) return null
  if (info.fullDiskAccess) return row('Full Disk Access', 'On')
  const node = row('Full Disk Access', 'Off', 'Disk measurement and backups skip protected folders.')
  if (host.device === thisMac.device) node.lastChild.replaceWith(pill('Open Privacy & Security…', () => openFullDiskAccess().catch(() => {})))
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

const softwareVersion = (info) => (info.build ? `${unknown(info.version)} (${info.build})` : unknown(info.version ?? (info.kernel && `Kernel ${info.kernel}`)))

function render(section, info, host) {
  section.replaceChildren(
    hero(info),
    heading('Hardware'),
    card(
      row('Chip', unknown(info.chip)),
      row('Memory', info.memory ? `${Math.round(info.memory / GIB)} GB` : 'Unknown'),
      info.modelIdentifier && row('Model identifier', info.modelIdentifier),
    ),
    heading('Software'),
    card(
      row(info.system, softwareVersion(info)),
      row('Name', unknown(info.hostname)),
      row('Uptime', info.booted ? span(nowSeconds() - info.booted) : 'Unknown'),
    ),
    heading('Workstation'),
    card(info.appVersion && row('App', info.appVersion), row('wsctl', info.wsctlVersion ?? 'Not found next to the app'), access(info, host)),
    heading('Configuration'),
    configuration(info.configuration),
  )
}

export function systemPage({ host }) {
  let section
  let shown = ''

  return {
    id: 'system',
    title: 'System',
    icon: 'system',
    colour: 'gray',
    keywords: 'macos linux version kernel model chip memory uptime hostname flake commit apply wsctl full disk access permission',
    every: 30000,
    mount(target) {
      section = target
    },
    async refresh() {
      const info = await host.systemInfo()
      const view = JSON.stringify({ ...info, booted: Math.floor((nowSeconds() - info.booted) / 60) })
      if (view !== shown) {
        shown = view
        render(section, info, host)
      }
    },
  }
}
