import { card, heading, make, quiet, row } from './elements.js'
import { appInventory } from './host.js'

const SOURCES = [
  ['undeclared', 'Not Declared', 'Not in the configuration. Declare them or remove them.'],
  ['home-manager', 'Home Manager', null],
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
  return node
}

function sources(apps) {
  return SOURCES.flatMap(([source, title, note]) => {
    const matching = apps.filter((app) => app.source === source)
    if (!matching.length) return []
    const header = heading(`${title}`)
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
  return [
    heading('Default Apps'),
    card(
      ...inventory.defaultApps.map((group) => row(group.app, `${group.types.length} ${group.types.length === 1 ? 'type' : 'types'}`, typeList(group.types))),
      ...inventory.replaced.map((swap) => row(swap.from, swap.to, 'Always replaced')),
    ),
  ]
}

function merges(inventory) {
  if (!inventory.merges.length) return []
  return [
    heading('Merged App Settings'),
    quiet('Workstation merges these settings into the live files on every apply.'),
    card(...inventory.merges.map((merge) => row(merge.name, `${merge.files.length} ${merge.files.length === 1 ? 'file' : 'files'}`, merge.files.join(', ')))),
  ]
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
