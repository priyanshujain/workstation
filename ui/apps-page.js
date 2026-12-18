import { appLink, appPageId, typeCount } from './app-detail-page.js'
import { SOURCES, loadInventory, mergeCard } from './app-declarations.js'
import { card, heading, make, quiet } from './elements.js'

let section
let go
let shown = ''

const appRow = (app) => appLink(app, app.bundleId, app.detail, go)

function sources(apps) {
  return SOURCES.flatMap(([source, title, note]) => {
    const matching = apps.filter((app) => app.source === source)
    if (!matching.length) return []
    const header = heading(title)
    header.append(make('span', 'count', String(matching.length)))
    return [header, ...(note ? [quiet(note)] : []), card(...matching.map(appRow))]
  })
}

function defaults(inventory) {
  if (!inventory.defaultApps.length && !inventory.replaced.length) return []
  return [
    heading('Default Apps'),
    card(
      ...inventory.defaultApps.map((group) => appLink(group.app, typeCount(group.types), null, go)),
      ...inventory.replaced.map((swap) => appLink(swap.from, `Replaced by ${swap.to.name}`, null, go)),
    ),
  ]
}

function merges(inventory) {
  if (!inventory.merges.length) return []
  const stack = make('div', 'card-stack')
  stack.append(...inventory.merges.map((merge) => mergeCard(merge, merge.app && (() => go(appPageId(merge.app))))))
  return [heading('Merged App Settings'), quiet('Apps write these files themselves. Workstation merges the declared settings back in on every apply.'), stack]
}

export const appsPage = {
  id: 'apps',
  title: 'Apps',
  icon: 'apps',
  colour: 'indigo',
  keywords: 'applications installed declared home manager homebrew cask app store default apps file types merged settings',
  every: 60000,
  mount(target, navigate) {
    section = target
    go = navigate
  },
  async refresh() {
    const inventory = await loadInventory()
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
