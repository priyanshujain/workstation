import { icon, make } from './elements.js'

const MOST_AT_ONCE = 4
const known = new Map()
const queues = new Map()

function pump(host) {
  const queue = queues.get(host.device)
  while (queue.loading < MOST_AT_ONCE && queue.waiting.length) {
    const { key, path, size, settle } = queue.waiting.shift()
    queue.loading += 1
    host
      .appIcon(path, size)
      .then(settle, () => {
        known.delete(key)
        settle(null)
      })
      .finally(() => {
        queue.loading -= 1
        pump(host)
      })
  }
}

function dataUrl(host, path, size) {
  const key = `${host.device} ${size} ${path}`
  if (!known.has(key)) {
    if (!queues.has(host.device)) queues.set(host.device, { waiting: [], loading: 0 })
    known.set(key, new Promise((settle) => queues.get(host.device).waiting.push({ key, path, size, settle })))
    pump(host)
  }
  return known.get(key)
}

export function forgetIcons(device) {
  for (const key of known.keys()) if (key.startsWith(`${device} `)) known.delete(key)
}

export function appImage(host, path, points, className = 'app-icon', name = '') {
  const holder = make('span', className)
  holder.style.setProperty('--icon', `${points}px`)
  const letter = name.trim().charAt(0).toUpperCase()
  const plain = () => holder.replaceChildren(letter ? make('b', null, letter) : icon('apps'))
  if (!path) {
    plain()
    return holder
  }
  dataUrl(host, path, points > 32 ? 128 : points > 16 ? 64 : 32).then((url) => {
    if (!url) {
      plain()
      return
    }
    const image = make('img')
    image.alt = ''
    image.addEventListener('error', () => {
      holder.classList.remove('loaded')
      plain()
    })
    image.src = url
    holder.replaceChildren(image)
    holder.classList.add('loaded')
  })
  return holder
}
