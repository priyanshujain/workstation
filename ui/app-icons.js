import { icon, make } from './elements.js'
import { appIcon } from './host.js'

const MOST_AT_ONCE = 4
const known = new Map()
const waiting = []
let loading = 0

function pump() {
  while (loading < MOST_AT_ONCE && waiting.length) {
    const { key, path, size, settle } = waiting.shift()
    loading += 1
    appIcon(path, size)
      .then(settle, () => {
        known.delete(key)
        settle(null)
      })
      .finally(() => {
        loading -= 1
        pump()
      })
  }
}

function dataUrl(path, size) {
  const key = `${size} ${path}`
  if (!known.has(key)) {
    known.set(key, new Promise((settle) => waiting.push({ key, path, size, settle })))
    pump()
  }
  return known.get(key)
}

export function appImage(path, points, className = 'app-icon') {
  const holder = make('span', className)
  holder.style.setProperty('--icon', `${points}px`)
  if (!path) {
    holder.append(icon('apps'))
    return holder
  }
  dataUrl(path, points > 32 ? 128 : points > 16 ? 64 : 32).then((url) => {
    if (!url) return
    const image = make('img')
    image.alt = ''
    image.src = url
    holder.replaceChildren(image)
    holder.classList.add('loaded')
  })
  return holder
}
