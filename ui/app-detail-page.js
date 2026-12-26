import { appImage } from './app-icons.js'
import { inventoryNow, inventorySeen, mergeCard, sourceOf } from './app-declarations.js'
import { card, heading, icon, make, row } from './elements.js'
import { ago, when } from './time-text.js'

const PAGE = 'app-'
const STATE_WORDS = { unset: 'No default app', fixed: 'macOS will not reassign it', unknown: 'Unknown to macOS' }

export const appPageId = (app) => `${PAGE}${app.key}`
export const isAppPage = (id) => id.startsWith(PAGE) && id.length > PAGE.length

const PACKAGE = 'package:'
const isPackage = (app) => app.key.startsWith(PACKAGE)

export function appTitle(id, host) {
  const key = id.slice(PAGE.length)
  const known = host && inventorySeen(host)?.apps.find((app) => app.key === key || app.bundleId === key)
  if (known) return known.name
  if (key.startsWith(PACKAGE)) return key.slice(PACKAGE.length)
  if (key.startsWith('/')) return key.slice(key.lastIndexOf('/') + 1).replace(/\.app$/, '')
  return key.slice(key.lastIndexOf('.') + 1)
}

export function appLink(host, app, note, value, go) {
  const opens = app.source !== 'missing'
  const node = make(opens ? 'button' : 'div', opens ? 'row app link' : 'row app')
  const label = make('span', 'label', app.name)
  if (note) label.append(make('small', null, note))
  if (!isPackage(app)) node.append(appImage(host, app.icon, 28, 'app-icon', app.name))
  node.append(label)
  if (value) node.append(make('span', 'value', value))
  if (opens) {
    node.type = 'button'
    node.append(icon('chevron', 'chevron'))
    node.addEventListener('click', () => go(appPageId(app)))
  }
  return node
}

const counted = (count, noun) => (count === 1 ? `1 ${noun}` : `${count} ${noun}s`)

export const claimCount = (types, schemes) =>
  [types && counted(types, 'file type'), schemes && counted(schemes, 'link type')].filter(Boolean).join(', ')

const listing = (app, inventory) => [...inventory.apps, ...inventory.packages].find((found) => found.key === app.key)

function declaration(app, inventory) {
  const listed = listing(app, inventory)
  if (listed) {
    const [, title, note] = sourceOf(listed)
    return [title, isPackage(app) ? note : (listed.detail ?? note)]
  }
  return ['Not declared', app.path?.startsWith('/System/') ? 'Part of macOS.' : null]
}

function hero(host, found) {
  const node = make('div', 'card hero app-hero')
  const who = make('span', 'who')
  who.append(make('strong', null, found.app.name), make('small', null, found.app.path || isPackage(found.app) ? (found.version ? `Version ${found.version}` : 'No version') : 'Not installed.'))
  if (found.description) who.append(make('small', null, found.description))
  if (!isPackage(found.app)) node.append(appImage(host, found.app.icon, 64, 'app-icon', found.app.name))
  node.append(who)
  return node
}

function location(path) {
  const node = row('Location')
  node.querySelector('.label').append(make('small', 'mono selectable', path))
  return node
}

function defaultsSummary(found) {
  const files = [...found.extensions, ...found.contentTypes]
  const all = [...files, ...found.schemes]
  const elsewhere = all.filter((kind) => kind.state === 'other' || kind.state === 'unset').length
  const stuck = all.filter((kind) => kind.state === 'fixed' || kind.state === 'unknown').length
  const open = elsewhere ? `${elsewhere} open in another app right now` : `All ${stuck ? 'others ' : ''}open in ${found.app.name} right now`
  const node = row('Default for', claimCount(files.length, found.schemes.length), stuck ? `${stuck} cannot be assigned. ${open}` : open)
  if (elsewhere) node.querySelector('small').classList.add('warning')
  return node
}

const LONG_VALUE = 40

function fact(label, value) {
  if (!value) return null
  if (value.length < LONG_VALUE) return row(label, value)
  const node = row(label)
  node.querySelector('.label').append(make('small', 'selectable', value))
  return node
}

function details(found, inventory) {
  const [source, note] = declaration(found.app, inventory)
  const rows = [row('Declared by', source, note)]
  if (found.app.bundleId) rows.push(row('App ID', make('span', 'value mono selectable', found.app.bundleId)))
  if (found.app.path) rows.push(location(found.app.path))
  if (found.extensions.length || found.contentTypes.length || found.schemes.length) rows.push(defaultsSummary(found))
  if (found.size) rows.push(row('Size on disk', found.size.text))
  if (found.lastUsed) rows.push(row('Last used', ago(found.lastUsed)))
  rows.push(
    fact('Package', found.package),
    fact('Store path', found.storePath),
    fact('Installed', found.installed && when(found.installed)),
    fact('Reason', found.reason),
    fact('Required by', found.requiredBy),
    fact('Licence', found.licence),
    fact('Website', found.website),
  )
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

function schemes(found) {
  if (!found.schemes.length) return []
  const header = heading('Link Types')
  header.append(make('span', 'count', String(found.schemes.length)))
  return [header, card(...found.schemes.map(typeRow))]
}

function replacements(host, found, go) {
  const parts = []
  if (found.replaces.length) parts.push(heading('Replaces'), card(...found.replaces.map((app) => appLink(host, app, `Files that open in ${app.name} open in ${found.app.name} instead`, null, go))))
  if (found.replacedBy) parts.push(heading('Replaced By'), card(appLink(host, found.replacedBy, `Files that open in ${found.app.name} open in ${found.replacedBy.name} instead`, null, go)))
  return parts
}

function merges(host, found, inventory) {
  const own = inventory.merges.filter((merge) => merge.app && merge.app.key === found.app.key)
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
      const [detail, inventory] = await Promise.all([host.appDetail(key), inventoryNow(host)])
      const found = { ...detail, schemes: detail.schemes ?? [] }
      const view = JSON.stringify([found, listing(found.app, inventory), inventory.merges])
      if (view === shown) return
      shown = view
      section.replaceChildren(
        hero(host, found),
        ...details(found, inventory),
        ...extensions(found),
        ...contentTypes(found),
        ...schemes(found),
        ...replacements(host, found, go),
        ...merges(host, found, inventory),
      )
    },
  }
}
