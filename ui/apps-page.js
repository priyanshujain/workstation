import { appLink, appPageId, claimCount } from './app-detail-page.js'
import { SOURCES, loadInventory, mergeCard, sourceOf } from './app-declarations.js'
import { card, heading, make, quiet } from './elements.js'

export function appsPage({ host, go }) {
  let section
  let shown = ''

  function sources(apps) {
    return SOURCES.flatMap(([source, title, note]) => {
      const matching = apps.filter((app) => app.source === source)
      if (!matching.length) return []
      const header = heading(title)
      header.append(make('span', 'count', String(matching.length)))
      return [header, ...(note ? [quiet(note)] : []), card(...matching.map((app) => appLink(host, app, app.bundleId, app.detail, go)))]
    })
  }

  function defaults(inventory) {
    if (!inventory.defaultApps.length && !inventory.replaced.length) return []
    return [
      heading('Default Apps'),
      card(
        ...inventory.defaultApps.map((group) => appLink(host, group.app, claimCount(group.types, group.schemes), null, go)),
        ...inventory.replaced.map((swap) => appLink(host, swap.from, `Replaced by ${swap.to.name}`, null, go)),
      ),
    ]
  }

  function merges(inventory) {
    if (!inventory.merges.length) return []
    const stack = make('div', 'card-stack')
    stack.append(...inventory.merges.map((merge) => mergeCard(host, merge, merge.app && (() => go(appPageId(merge.app))))))
    return [heading('Merged App Settings'), quiet('Apps write these files themselves. Workstation merges the declared settings back in on every apply.'), stack]
  }

  function packages(inventory) {
    if (!inventory.packages.length) return []
    const header = heading('Packages')
    header.append(make('span', 'count', String(inventory.packages.length)))
    return [header, card(...inventory.packages.map((app) => appLink(host, app, sourceOf(app)[1], app.detail, go)))]
  }

  return {
    id: 'apps',
    title: 'Apps',
    icon: 'apps',
    colour: 'indigo',
    keywords: 'applications packages dependencies installed declared home manager homebrew cask formula pacman aur app store default apps file types merged settings',
    every: 60000,
    mount(target) {
      section = target
    },
    async refresh() {
      const inventory = await loadInventory(host)
      const view = JSON.stringify(inventory)
      if (view === shown) return
      shown = view
      section.replaceChildren(
        ...inventory.problems.map((problem) => quiet(problem)),
        ...sources(inventory.apps),
        ...defaults(inventory),
        ...merges(inventory),
        ...packages(inventory),
      )
    },
  }
}
