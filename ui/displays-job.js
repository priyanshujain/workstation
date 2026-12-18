import { card, heading, make, quiet, row } from './elements.js'
import { displays } from './host.js'

function tags(screen) {
  const node = make('span', 'tags')
  if (screen.main) node.append(make('span', 'tag', 'Menu bar'))
  if (screen.pinned) node.append(make('span', 'tag accent', 'Pinned'))
  return node
}

function screenRow(screen) {
  const name = screen.name ?? (screen.builtin ? 'Built-in display' : 'Display')
  const node = make('div', 'row')
  const label = make('span', 'label', name)
  label.append(make('small', null, `${screen.position[0].toUpperCase()}${screen.position.slice(1)}, ${screen.resolution}`), make('small', 'mono', screen.key))
  node.append(label, tags(screen))
  return node
}

export const displaysExtras = () => {
  let holder
  let shown = ''
  return {
    mount(target) {
      holder = target
    },
    async refresh() {
      const found = await displays()
      const view = JSON.stringify(found)
      if (view === shown) return
      shown = view
      const pinnedHere = found.connected.some((screen) => screen.pinned)
      const pinnedNote = found.pinned ? (pinnedHere ? 'Connected' : 'Not connected now') : 'No display is pinned'
      holder.replaceChildren(
        heading('Menu Bar Display'),
        card(row('Pinned display', found.pinned ? make('span', 'value mono', found.pinned) : 'None', pinnedNote)),
        quiet('The Displays job keeps the menu bar on the pinned display whenever it is connected.'),
        heading('Connected Displays'),
        found.connected.length ? card(...found.connected.map(screenRow)) : card(quiet(found.problem ?? 'No displays found.')),
        ...(found.problem && found.connected.length ? [quiet(found.problem)] : []),
      )
    },
  }
}
