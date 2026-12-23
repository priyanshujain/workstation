import { card, heading, icon, link, make } from './elements.js'

const COLOURED_KINDS = 5

export const VERDICTS = { safe: 'Safe', refetch: 'Downloads again', keep: 'Keep', system: 'System', unknown: 'Unknown' }

const slotOf = (index) => (index < COLOURED_KINDS ? String(index + 1) : 'rest')
const totalBytes = (kinds) => kinds.reduce((sum, kind) => sum + kind.size.bytes, 0)

function segment(slot, bytes) {
  const node = make('span')
  node.dataset.slot = slot
  node.style.flexGrow = bytes
  return node
}

function bar(space, kinds) {
  const node = make('div', 'disk-bar')
  node.setAttribute('role', 'img')
  const coloured = kinds.slice(0, COLOURED_KINDS)
  const rest = (space?.used.bytes ?? totalBytes(kinds)) - totalBytes(coloured)
  node.append(...coloured.map((kind, index) => segment(slotOf(index), kind.size.bytes)))
  if (rest > 0) node.append(segment('rest', rest))
  if (space) node.append(segment('free', space.free.bytes))
  node.setAttribute('aria-label', coloured.map((kind) => `${kind.name} ${kind.size.text}`).join(', ') || 'Used and free space')
  return node
}

function kindRow(kind, index, go) {
  const node = make('button', 'row kind link')
  node.type = 'button'
  const swatch = make('i', 'swatch')
  swatch.dataset.slot = slotOf(index)
  const verdict = make('span', 'verdict', VERDICTS[kind.verdict] ?? kind.verdict)
  verdict.dataset.verdict = kind.verdict
  const label = make('span', 'label', kind.name)
  if (kind.notes?.length) label.append(make('small', null, kind.notes.join(', ')))
  node.append(swatch, label, verdict, make('span', 'value amount', kind.size.text), icon('chevron', 'chevron'))
  node.addEventListener('click', () => go(`disk-${kind.name}`))
  return node
}

function overview(space, measurement, kinds) {
  const node = make('div', 'card padded')
  const headline = make('p', 'headline')
  headline.append(make('span', 'free', space ? `${space.free.text} free` : 'Free space unknown'), make('span', 'muted', space ? `${space.used.text} of ${space.total.text} used` : ''))
  const note = make('p', 'note')
  note.append(
    make('span', 'safe', measurement ? `${measurement.safe.text} safe to clean` : 'The split by kind appears after the next disk measurement.'),
    make('span', 'muted', measurement ? `Measured ${measurement.age}` : ''),
  )
  node.append(headline, bar(space, kinds), note)
  return node
}

export function diskPage({ host, go }) {
  let section
  let shown = ''

  return {
    id: 'disk',
    title: 'Disk',
    icon: 'disk',
    colour: 'teal',
    keywords: 'storage space free used clean caches',
    every: 10000,
    mount(target) {
      section = target
    },
    async refresh() {
      const { space, measurement } = await host.diskUsage()
      const kinds = measurement?.kinds ?? []
      const view = JSON.stringify([space, measurement])
      if (view === shown) return
      shown = view
      section.replaceChildren(
        overview(space, measurement, kinds),
        ...(kinds.length ? [heading('By Kind'), card(...kinds.map((kind, index) => kindRow(kind, index, go)))] : []),
        heading('Measurement'),
        card(link('Measured by', 'Disk job', () => go('job-disk'))),
      )
    },
  }
}
