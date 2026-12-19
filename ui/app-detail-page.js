import { appImage } from './app-icons.js'
import { SOURCES, inventoryNow, mergeCard } from './app-declarations.js'
import { card, heading, icon, make, row } from './elements.js'
import { ago } from './time-text.js'

const PAGE = 'app-'
const STATE_WORDS = { unset: 'No default app', fixed: 'macOS will not reassign it', unknown: 'Unknown to macOS' }

export const appPageId = (app) => `${PAGE}${app.key ?? app.path ?? app.bundleId}`
export const isAppPage = (id) => id.startsWith(PAGE) && id.length > PAGE.length

const isPackage = (key) => /^(package|desktop):/.test(key)

export function appTitle(id) {
  const key = id.slice(PAGE.length)
  if (isPackage(key)) return key.slice(key.indexOf(':') + 1)
  if (key.startsWith('/')) return key.slice(key.lastIndexOf('/') + 1).replace(/\.app$/, '')
  return key.slice(key.lastIndexOf('.') + 1)
}

export function appLink(host, app, note, value, go) {
  const opens = app.source !== 'missing' && Boolean(app.key ?? app.path ?? app.bundleId)
  const node = make(opens ? 'button' : 'div', opens ? 'row app link' : 'row app')
  const label = make('span', 'label', app.name)
  if (note) label.append(make('small', null, note))
  if (app.isApp !== false) node.append(appImage(host, app.icon ?? app.path, 28, 'app-icon', app.name))
  node.append(label)
  if (value) node.append(make('span', 'value', value))
  if (opens) {
    node.type = 'button'
    node.append(icon('chevron', 'chevron'))
    node.addEventListener('click', () => go(appPageId(app)))
  }
  return node
}

export const typeCount = (count) => (count === 1 ? '1 file type' : `${count} file types`)

function declaration(app, inventory) {
  const listed = inventory.apps.find((found) => found.path === app.path)
  if (listed) {
    const [, title, note] = SOURCES.find(([source]) => source === listed.source) ?? [null, listed.source, null]
    return [title, listed.detail ?? note]
  }
  return ['Not declared', app.path?.startsWith('/System/') ? 'Part of macOS.' : null]
}

function hero(host, found) {
  const node = make('div', 'card hero app-hero')
  const who = make('span', 'who')
  who.append(make('strong', null, found.app.name), make('small', null, found.app.path ? (found.version ? `Version ${found.version}` : 'No version') : 'Not installed. macOS does not know an app with this bundle ID.'))
  node.append(appImage(host, found.app.path, 64, 'app-icon', found.app.name), who)
  return node
}

function packagePage(host, found, inventory, key) {
  const node = make('div', 'card hero app-hero')
  const who = make('span', 'who')
  who.append(make('strong', null, found.name))
  if (found.description) who.append(make('small', null, found.description))
  node.append(appImage(host, found.icon, 64, 'app-icon', found.name), who)
  const listed = inventory.apps.find((app) => app.key === key)
  const [, source, note] = SOURCES.find(([name]) => name === listed?.source) ?? [null, 'Not declared', null]
  const facts = found.facts.map(([label, value]) => {
    if (value.length < 40) return row(label, value)
    const fact = row(label)
    fact.querySelector('.label').append(make('small', 'selectable', value))
    return fact
  })
  return [node, heading('Details'), card(row('Declared by', source, note), ...facts)]
}

function location(path) {
  const node = row('Location')
  node.querySelector('.label').append(make('small', 'mono selectable', path))
  return node
}

function defaultsSummary(found) {
  const all = [...found.extensions, ...found.contentTypes]
  const elsewhere = all.filter((kind) => kind.state === 'other' || kind.state === 'unset').length
  const stuck = all.filter((kind) => kind.state === 'fixed' || kind.state === 'unknown').length
  const open = elsewhere ? `${elsewhere} open in another app right now` : `All ${stuck ? 'others ' : ''}open in ${found.app.name} right now`
  const node = row('Default for', typeCount(all.length), stuck ? `${stuck} cannot be assigned. ${open}` : open)
  if (elsewhere) node.querySelector('small').classList.add('warning')
  return node
}

function details(found, inventory) {
  const [source, note] = declaration(found.app, inventory)
  const rows = [row('Declared by', source, note)]
  if (found.app.bundleId) rows.push(row('Bundle ID', make('span', 'value mono selectable', found.app.bundleId)))
  if (found.app.path) rows.push(location(found.app.path))
  if (found.extensions.length || found.contentTypes.length) rows.push(defaultsSummary(found))
  if (found.size) rows.push(row('Size on disk', found.size.text))
  if (found.lastUsed) rows.push(row('Last used', ago(found.lastUsed)))
  return [heading('Details'), card(...rows)]
}

function chip(kind) {
  const node = make('span', `tag type-chip ${kind.state}`, `.${kind.key}`)
  const where = kind.state === 'other' ? `Opens in ${kind.opensIn}` : STATE_WORDS[kind.state]
  node.title = [kind.description, where].filter(Boolean).join('. ')
  return node
}

function extensions(found) {
  if (!found.extensions.length) return []
  const header = heading('File Extensions')
  header.append(make('span', 'count', String(found.extensions.length)))
  const chips = make('div', 'card padded type-chips')
  chips.append(...found.extensions.map(chip))
  return [header, chips]
}

function typeRow(kind) {
  const node = row(kind.description ?? kind.key, null, kind.description ? kind.key : null)
  node.classList.add('content-type')
  if (kind.state === 'matches') node.append(icon('check', 'found'))
  else node.append(make('span', kind.state === 'other' || kind.state === 'unset' ? 'state warning' : 'state', kind.state === 'other' ? `Opens in ${kind.opensIn}` : STATE_WORDS[kind.state]))
  return node
}

function contentTypes(found) {
  if (!found.contentTypes.length) return []
  const header = heading('Document Types')
  header.append(make('span', 'count', String(found.contentTypes.length)))
  return [header, card(...found.contentTypes.map(typeRow))]
}

function replacements(host, found, go) {
  const parts = []
  if (found.replaces.length) parts.push(heading('Replaces'), card(...found.replaces.map((app) => appLink(host, app, `Files that open in ${app.name} open in ${found.app.name} instead`, null, go))))
  if (found.replacedBy) parts.push(heading('Replaced By'), card(appLink(host, found.replacedBy, `Files that open in ${found.app.name} open in ${found.replacedBy.name} instead`, null, go)))
  return parts
}

function merges(host, found, inventory) {
  const own = inventory.merges.filter((merge) => merge.app && merge.app.path === found.app.path)
  if (!own.length) return []
  const stack = make('div', 'card-stack')
  stack.append(...own.map((merge) => mergeCard(host, merge)))
  return [heading('Merged Settings'), stack]
}

export function appDetailPage(id, { host, go }) {
  const key = id.slice(PAGE.length)
  let section
  let shown = ''

  return {
    id,
    every: null,
    mount(target) {
      section = target
    },
    async refresh() {
      const [found, inventory] = await Promise.all([host.appDetail(key), inventoryNow(host)])
      const view = JSON.stringify([found, inventory.apps.find((app) => (found.app ? app.path === found.app.path : app.key === key)), inventory.merges])
      if (view === shown) return
      shown = view
      if (isPackage(key)) {
        section.replaceChildren(...packagePage(host, found, inventory, key))
        return
      }
      section.replaceChildren(
        hero(host, found),
        ...details(found, inventory),
        ...extensions(found),
        ...contentTypes(found),
        ...replacements(host, found, go),
        ...merges(host, found, inventory),
      )
    },
  }
}
