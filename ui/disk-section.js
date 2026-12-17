import { element, fromTemplate, setText } from './elements.js'
import { diskUsage } from './host.js'

const COLOURED_KINDS = 5

const bar = element('disk-bar')
const kindList = element('disk-kinds')

const slotOf = (index) => (index < COLOURED_KINDS ? String(index + 1) : 'rest')
const totalBytes = (kinds) => kinds.reduce((sum, kind) => sum + kind.size.bytes, 0)

function segment(slot, bytes) {
  const node = document.createElement('span')
  node.dataset.slot = slot
  node.style.flexGrow = bytes
  return node
}

function showBar(space, kinds) {
  const coloured = kinds.slice(0, COLOURED_KINDS)
  const rest = (space?.used.bytes ?? totalBytes(kinds)) - totalBytes(coloured)
  const segments = coloured.map((kind, index) => segment(slotOf(index), kind.size.bytes))
  if (rest > 0) segments.push(segment('rest', rest))
  if (space) segments.push(segment('free', space.free.bytes))
  bar.hidden = segments.length === 0
  bar.replaceChildren(...segments)
  bar.setAttribute('aria-label', coloured.map((kind) => `${kind.name} ${kind.size.text}`).join(', ') || 'Used and free space')
}

function kindItem(kind, index) {
  const item = fromTemplate('kind-item')
  item.querySelector('.swatch').dataset.slot = slotOf(index)
  item.querySelector('.name').textContent = kind.name
  item.querySelector('.amount').textContent = kind.size.text
  item.querySelector('.verdict').textContent = kind.verdict
  item.querySelector('.verdict').dataset.verdict = kind.verdict
  return item
}

export async function refreshDisk() {
  const { space, measurement } = await diskUsage().catch(() => ({}))
  const kinds = measurement?.kinds ?? []
  setText(element('disk-free'), space ? `${space.free.text} free` : 'Free space unknown')
  setText(element('disk-used'), space ? `${space.used.text} of ${space.total.text} used` : '')
  setText(element('disk-safe'), measurement ? `${measurement.safe.text} safe to clean` : 'The split by kind appears after the next disk measurement.')
  setText(element('disk-age'), measurement ? `Measured ${measurement.age}` : '')
  showBar(space, kinds)
  kindList.hidden = kinds.length === 0
  kindList.replaceChildren(...kinds.map(kindItem))
}
