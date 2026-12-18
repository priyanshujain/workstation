import { appImage } from './app-icons.js'
import { badge, card, heading, icon, make, quiet, row } from './elements.js'
import { appInventory } from './host.js'

const SOURCES = [
  ['undeclared', 'Not Declared', 'Not in the configuration. Declare them or remove them.'],
  ['home-manager', 'Home Manager', null],
  ['home-activation', 'Home Manager Activation', 'Named by a Home Manager activation step.'],
  ['nix-darwin', 'nix-darwin', null],
  ['cask', 'Homebrew Casks', null],
  ['app-store', 'Mac App Store', 'Declared through an App Store check.'],
  ['check', 'Declared Checks', null],
  ['built-in', 'Built In', 'Part of macOS.'],
]
const SHORT_LIST = 6

let section
let shown = ''

function appRow(app) {
  const node = row(app.name, app.detail, app.bundleId)
  node.classList.add('app')
  node.prepend(appImage(app.path, 28))
  return node
}

function sources(apps) {
  return SOURCES.flatMap(([source, title, note]) => {
    const matching = apps.filter((app) => app.source === source)
    if (!matching.length) return []
    const header = heading(title)
    header.append(make('span', 'count', String(matching.length)))
    return [header, ...(note ? [quiet(note)] : []), card(...matching.map(appRow))]
  })
}

function typeList(types) {
  const shownTypes = types.slice(0, SHORT_LIST).join(', ')
  return types.length > SHORT_LIST ? `${shownTypes} and ${types.length - SHORT_LIST} more` : shownTypes
}

function defaults(inventory) {
  if (!inventory.defaultApps.length && !inventory.replaced.length) return []
  const byName = new Map(inventory.apps.map((app) => [app.name, app.path]))
  const withIcon = (node, name) => {
    node.classList.add('app')
    node.prepend(appImage(byName.get(name), 28))
    return node
  }
  return [
    heading('Default Apps'),
    card(
      ...inventory.defaultApps.map((group) => withIcon(row(group.app, `${group.types.length} ${group.types.length === 1 ? 'type' : 'types'}`, typeList(group.types)), group.app)),
      ...inventory.replaced.map((swap) => withIcon(row(swap.from, swap.to, 'Always replaced'), swap.from)),
    ),
  ]
}

function fileRow(file) {
  const node = make('div', 'row merged-file')
  const slash = file.path.lastIndexOf('/')
  const label = make('span', 'label', file.path.slice(slash + 1))
  label.append(make('small', null, file.path.slice(0, slash)))
  node.append(label)
  if (file.found) node.append(icon('check', 'found'))
  else node.append(make('span', 'state', 'Not found'))
  node.title = file.found ? 'The file exists' : 'The app has not written this file yet'
  return node
}

function mergeCard(merge) {
  const head = make('div', 'row merge-head')
  head.append(merge.app ? appImage(merge.app.path, 32) : badge('settings', 'gray', 'badge medium'))
  const who = make('span', 'label', merge.app?.name ?? merge.name)
  const files = merge.files.length === 1 ? '1 file' : `${merge.files.length} files`
  who.append(make('small', null, merge.app && merge.app.name.toLowerCase() !== merge.name ? `${merge.name}, ${files}` : files))
  head.append(who)
  return card(head, ...merge.files.map(fileRow))
}

function merges(inventory) {
  if (!inventory.merges.length) return []
  const stack = make('div', 'card-stack')
  stack.append(...inventory.merges.map(mergeCard))
  return [heading('Merged App Settings'), quiet('Apps write these files themselves. Workstation merges the declared settings back in on every apply.'), stack]
}

export const appsPage = {
  id: 'apps',
  title: 'Apps',
  icon: 'apps',
  colour: 'indigo',
  keywords: 'applications installed declared home manager homebrew cask app store default apps file types merged settings',
  every: 60000,
  mount(target) {
    section = target
  },
  async refresh() {
    const inventory = await appInventory()
    const view = JSON.stringify(inventory)
    if (view === shown) return
    shown = view
    section.replaceChildren(
      ...inventory.problems.map((problem) => quiet(problem)),
      ...sources(inventory.apps),
      ...defaults(inventory),
      ...merges(inventory),
    )
  },
}
