import { card, heading, make, quiet, row } from './elements.js'
import { displays } from './host.js'

const GAP_PX = 3

const nameOf = (screen) => screen.name ?? (screen.builtin ? 'Built-in Display' : 'Display')

function arrangement(screens) {
  const left = Math.min(...screens.map((screen) => screen.frame[0]))
  const top = Math.min(...screens.map((screen) => screen.frame[1]))
  const right = Math.max(...screens.map((screen) => screen.frame[0] + screen.frame[2]))
  const bottom = Math.max(...screens.map((screen) => screen.frame[1] + screen.frame[3]))
  const node = make('div', 'arrangement')
  node.setAttribute('role', 'img')
  node.setAttribute('aria-label', screens.map((screen) => `${nameOf(screen)}, ${screen.position}`).join('; '))
  node.style.setProperty('--ratio', (right - left) / (bottom - top))
  for (const screen of screens) {
    const [x, y, width, height] = screen.frame
    const tile = make('div', 'screen')
    tile.style.left = `calc(${((x - left) / (right - left)) * 100}% + ${GAP_PX}px)`
    tile.style.top = `calc(${((y - top) / (bottom - top)) * 100}% + ${GAP_PX}px)`
    tile.style.width = `calc(${(width / (right - left)) * 100}% - ${GAP_PX * 2}px)`
    tile.style.height = `calc(${(height / (bottom - top)) * 100}% - ${GAP_PX * 2}px)`
    if (screen.main) tile.append(make('span', 'menu-bar'))
    tile.dataset.pinned = screen.pinned
    const caption = make('span', 'caption', nameOf(screen))
    if (screen.pinned) caption.append(make('small', null, 'Pinned'))
    tile.append(caption)
    node.append(tile)
  }
  const frame = make('div', 'card padded arrangement-card')
  frame.append(node)
  return frame
}

function tags(screen) {
  const node = make('span', 'tags')
  if (screen.main) node.append(make('span', 'tag', 'Menu Bar'))
  if (screen.pinned) node.append(make('span', 'tag accent', 'Pinned'))
  return node
}

function screenRow(screen) {
  const node = make('div', 'row')
  const label = make('span', 'label', nameOf(screen))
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
        heading('Arrangement'),
        found.connected.length ? arrangement(found.connected) : card(quiet(found.problem ?? 'No displays found.')),
        quiet('The white bar marks the display that holds the menu bar. The Displays job keeps it on the pinned display whenever that display is connected.'),
        ...(found.connected.length ? [heading('Connected Displays'), card(...found.connected.map(screenRow))] : []),
        heading('Menu Bar Display'),
        card(row('Pinned display', found.pinned ? make('span', 'value mono', found.pinned) : 'None', pinnedNote)),
        ...(found.problem && found.connected.length ? [quiet(found.problem)] : []),
      )
    },
  }
}
