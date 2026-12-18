const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' })
const moment = new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'short' })
const STEPS = [
  [60, 'second'],
  [3600, 'minute'],
  [86400, 'hour'],
  [604800, 'day'],
  [2629800, 'week'],
  [31557600, 'month'],
  [Infinity, 'year'],
]
const SIZES = { second: 1, minute: 60, hour: 3600, day: 86400, week: 604800, month: 2629800, year: 31557600 }

export const nowSeconds = () => Math.floor(Date.now() / 1000)

export function ago(seconds) {
  const elapsed = nowSeconds() - seconds
  if (elapsed < 45) return 'just now'
  const [, unit] = STEPS.find(([limit]) => elapsed < limit)
  return relative.format(-Math.round(elapsed / SIZES[unit]), unit)
}

export const when = (seconds) => moment.format(new Date(seconds * 1000))

export function span(seconds) {
  if (seconds < 1) return 'under a second'
  if (seconds < 60) return `${seconds} s`
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ${seconds % 60 ? `${seconds % 60} s` : ''}`.trim()
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h ${Math.floor((seconds % 3600) / 60)} min`
  return `${Math.floor(seconds / 86400)} d ${Math.floor((seconds % 86400) / 3600)} h`
}
