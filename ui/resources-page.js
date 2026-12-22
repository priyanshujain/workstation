import { card, heading, make, pill, quiet, row, setText } from './elements.js'
import { ago, nowSeconds, when } from './time-text.js'

const PERIODS = [
  ['hour', '1 Hour'],
  ['day', '24 Hours'],
  ['week', '7 Days'],
  ['month', '30 Days'],
  ['quarter', '90 Days'],
]
const TITLES = { cpu: 'CPU', memory: 'Memory', gpu: 'GPU', disk: 'Disk', network: 'Network', energy: 'Power' }
const TOP_APPS = 10
const TOP_IDLE_APPS = 5
const STALE_AFTER = 600

const decimals = (value) => (value >= 100 ? 0 : value >= 10 ? 1 : 2)
const number = (value) => value.toFixed(decimals(Math.abs(value)))

function sized(amount, step) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = Math.abs(amount)
  let unit = 0
  while (value >= step && unit < units.length - 1) {
    value /= step
    unit += 1
  }
  return `${amount < 0 ? '-' : ''}${unit ? value.toFixed(value >= 10 ? 0 : 1) : Math.round(value)} ${units[unit]}`
}

const memory = (bytes) => sized(bytes, 1024)
const moved = (bytes) => sized(bytes, 1000)
const cores = (value) => `${number(value)} cores`
const percent = (share) => `${(share * 100).toFixed(share < 0.1 ? 1 : 0)}%`

const RATES = {
  cpu: cores,
  memory,
  gpu: percent,
  disk: (value) => `${moved(value)}/s`,
  network: (value) => `${moved(value)}/s`,
  energy: (value) => `${number(value)} W`,
}

function length(seconds) {
  const whole = Math.max(0, Math.round(seconds))
  if (whole < 60) return `${whole} s`
  if (whole < 3600) return `${Math.floor(whole / 60)} min`
  return `${Math.floor(whole / 3600)} h ${Math.floor((whole % 3600) / 60)} min`
}

const shown = (kind, value) => (value === null ? 'not measured' : RATES[kind](value))
const atBusyTimes = (kind, resource, value) => (value === null && resource.average !== null ? 'no active time' : shown(kind, value))
const labelOf = (app) => (app.context ? `${app.name} (${app.context})` : app.name)

const APP_FIGURES = {
  cpu: { order: (app) => app.cpuSeconds, text: (app) => `${number(app.cpuSeconds / 3600)} core h, ${percent(app.cpuShare)}` },
  memory: { order: (app) => app.memory, text: (app) => `${memory(app.memory)}, peak ${memory(app.memoryPeak)}` },
  gpu: { order: (app) => app.gpuSeconds, text: (app) => `${length(app.gpuSeconds)}, ${percent(app.gpuShare)}` },
  disk: { order: (app) => app.diskRead + app.diskWritten, text: (app) => `${moved(app.diskRead)} read, ${moved(app.diskWritten)} written` },
  network: { order: (app) => app.network ?? 0, text: (app) => (app.network === null ? 'not measured' : moved(app.network)) },
  energy: { order: (app) => app.energyJoules, text: (app) => `${number(app.energyJoules / 3600)} Wh` },
}

const IDLE_FIGURES = {
  cpu: (idle) => idle.cpuCores,
  memory: (idle) => idle.memory,
  gpu: (idle) => idle.gpuShare,
  disk: (idle) => idle.diskPerSecond,
  network: (idle) => idle.networkPerSecond,
  energy: (idle) => idle.watts,
}

function unattributedText(kind, resource) {
  if (kind === 'memory') return shown(kind, resource.unattributed)
  const total = resource.unattributedTotal
  if (total === null) return 'not measured'
  if (kind === 'cpu') return `${number(total / 3600)} core h`
  if (kind === 'gpu') return length(total)
  if (kind === 'energy') return `${number(total / 3600)} Wh`
  return moved(total)
}

function part(slot, amount) {
  const node = make('span')
  node.dataset.slot = slot
  node.style.flexGrow = amount
  return node
}

function meter(resource) {
  const { kind, capacity, average, busy, left } = resource
  if (capacity === null || average === null) return null
  const bar = make('div', 'disk-bar meter')
  const high = Math.max(busy ?? average, average)
  bar.setAttribute('role', 'img')
  bar.setAttribute('aria-label', `${TITLES[kind]}: ${shown(kind, average)} of ${shown(kind, capacity)}, ${atBusyTimes(kind, resource, left)} left at busy times`)
  bar.append(part('1', average), part('busy', high - average), part('free', Math.max(capacity - high, 0)))
  return bar
}

function resourceBlock(resource) {
  const { kind, capacity, average, busy, left } = resource
  const node = make('div', 'resource')
  const head = make('p', 'headline')
  const limit = capacity === null ? '' : ` of ${shown(kind, capacity)}`
  const measured = resource.partlyMeasured ? ', partly measured' : resource.appsOnly ? ', sum of apps' : ''
  head.append(make('strong', null, TITLES[kind]), make('span', 'muted', `${shown(kind, average)}${limit} on average${average === null ? '' : measured}`))
  const figures = [`Busy ${atBusyTimes(kind, resource, busy)}`]
  if (capacity === null) figures.push('no fixed limit')
  else figures.push(`left ${atBusyTimes(kind, resource, left)}`)
  const bar = meter(resource)
  if (bar) node.append(head, bar, make('p', 'note muted', figures.join(', ')))
  else node.append(head, make('p', 'note muted', figures.join(', ')))
  return node
}

function overview(report) {
  const node = make('div', 'card padded resources')
  const times = report.idleKnown ? `idle ${length(report.idleSeconds)}` : 'idle time not measured'
  node.append(
    make('p', 'note muted', `Awake ${length(report.awakeSeconds)}, ${times}, since ${when(report.from)}`),
    ...report.resources.map(resourceBlock),
    make('p', 'note muted', 'Busy is the 95th percentile of use while active. Left is capacity minus busy.'),
  )
  return node
}

function memoryCard(found) {
  const pair = (average, peak) => `${memory(average)}, peak ${memory(peak)}`
  return card(
    row('Used', pair(found.used, found.usedPeak), `of ${memory(found.capacity)}`),
    row('Compressed', pair(found.compressed, found.compressedPeak)),
    row('Swap', pair(found.swap, found.swapPeak)),
  )
}

function chips(chosen, choose) {
  const node = make('div', 'segmented')
  node.append(
    ...Object.entries(TITLES).map(([kind, title]) => {
      const button = pill(title, () => choose(kind))
      button.setAttribute('aria-pressed', String(kind === chosen))
      return button
    }),
  )
  return node
}

function topApps(report, kind) {
  const figures = APP_FIGURES[kind]
  const top = report.apps
    .filter((app) => figures.order(app) > 0)
    .sort((a, b) => figures.order(b) - figures.order(a))
    .slice(0, TOP_APPS)
  const resource = report.resources.find((found) => found.kind === kind)
  const meaning = resource.unattributed < 0 ? 'The app figures add up to more than the machine total' : 'Machine total minus the apps'
  const note = resource.partlyMeasured ? `${meaning}, over the measured part only` : meaning
  return card(
    ...top.map((app) => row(labelOf(app), figures.text(app))),
    ...(kind === 'energy' && report.apps.length && report.apps.every((app) => app.energyJoules === null) ? [row('Apps', 'not measured')] : []),
    row('Unattributed', unattributedText(kind, resource), resource.unattributed === null ? null : note),
  )
}

function idleUse(report, kind) {
  if (!report.idleKnown) return [quiet('Idle time was not measured in this period.')]
  if (report.idleSeconds <= 0) return [quiet('This device was not idle in this period.')]
  const value = IDLE_FIGURES[kind]
  const top = report.apps
    .filter((app) => app.idle && value(app.idle) > 0)
    .sort((a, b) => value(b.idle) - value(a.idle))
    .slice(0, TOP_IDLE_APPS)
  const resource = report.resources.find((found) => found.kind === kind)
  return [
    card(
      row('Average while idle', shown(kind, resource.idle), `${length(report.idleSeconds)} idle`),
      ...top.map((app) => row(labelOf(app), RATES[kind](value(app.idle)))),
    ),
  ]
}

const signed = (value, text, least) => (value === null || Math.abs(value) < least ? '' : ` (${value > 0 ? '+' : ''}${text(value)})`)

function recordedRow(app) {
  const used = app.used
  const figures = [
    `${cores(used.cpuCores)}${signed(app.cpuCoresChange, number, 0.005)}`,
    `memory ${memory(used.memory)}${signed(app.memoryChange, memory, 1024 ** 2)}`,
    `peak ${memory(used.memoryPeak)}`,
  ]
  if (used.gpuShare >= 0.001) figures.push(`GPU ${percent(used.gpuShare)}`)
  return row(labelOf(used), undefined, figures.join(', '))
}

function recordedApps(report) {
  const largest = (value) => [...report.apps].sort((a, b) => value(b.used) - value(a.used)).slice(0, TOP_APPS / 2)
  const chosen = new Set([...largest((used) => used.memoryPeak), ...largest((used) => used.cpuCores), ...largest((used) => used.gpuSeconds).filter((app) => app.used.gpuSeconds > 0)])
  return [...chosen].sort((a, b) => b.used.cpuCores - a.used.cpuCores)
}

function recordingDetail(report) {
  const { peaks } = report
  const network = peaks.networkPerSecond === null ? 'not measured' : RATES.network(peaks.networkPerSecond)
  const nodes = [
    row('CPU peak', cores(peaks.cpuCores), `${cores(peaks.cpuCoresLeft)} left`),
    row('Memory peak', memory(peaks.memory), `${memory(peaks.memoryLeft)} left, compressed ${memory(peaks.compressed)}, swap ${memory(peaks.swap)}`),
    peaks.gpuShare === null ? row('GPU peak', 'not measured') : row('GPU peak', percent(peaks.gpuShare), `${percent(peaks.gpuShareLeft)} left, sum of apps`),
    row('Disk and network peak', `${RATES.disk(peaks.diskPerSecond)}, ${network}`),
    row('Power peak', RATES.energy(peaks.watts)),
    ...recordedApps(report).map(recordedRow),
  ]
  if (report.coversFrom !== null) nodes.unshift(quiet(`Minute samples cover only the last ${length(report.during.to - report.coversFrom)} of this recording.`))
  if (!report.hasBefore) nodes.push(quiet('No samples from the 10 minutes before, so there is no change to show.'))
  else nodes.push(quiet('Changes compare with the 10 minutes before the recording.'))
  return nodes
}

function recordingState(recording) {
  if (recording.stop === null) return 'Recording now'
  const waiting = recording.report && !recording.report.complete ? ', last minute not in yet' : ''
  return `${length(recording.stop - recording.start)}${waiting}`
}

export function resourcesPage({ host }) {
  const open = new Set()
  let period = 'day'
  let kind = 'cpu'
  let found = null
  let asked = 0
  let drawn = ''
  const periods = make('div', 'segmented')
  const problem = make('p', 'message')
  const notice = make('p', 'quiet')
  const content = make('div', 'resource-content')
  const form = make('form', 'card recorder')
  const name = make('input')
  const action = make('button', 'pill')
  const status = make('span', 'label')
  const refused = make('p', 'message')
  const list = make('div', 'card')

  const running = () => found?.recordings.find((recording) => recording.stop === null)

  async function refresh() {
    const turn = ++asked
    let answer
    try {
      answer = await host.resources(period)
    } catch (failure) {
      if (turn !== asked) return
      found = null
      drawn = ''
      draw(String(failure))
      return
    }
    if (turn !== asked) return
    found = answer
    draw()
  }

  async function record(event) {
    event.preventDefault()
    action.disabled = true
    try {
      if (running()) await host.stopRecording()
      else {
        await host.startRecording(name.value.trim() || `Recording ${when(nowSeconds())}`)
        name.value = ''
      }
      setText(refused, '')
    } catch (failure) {
      setText(refused, String(failure))
    }
    refused.hidden = !refused.textContent
    action.disabled = false
    await refresh()
  }

  function choosePeriod(next) {
    period = next
    drawPeriods()
    refresh()
  }

  function chooseKind(next) {
    kind = next
    drawn = ''
    draw()
  }

  function drawPeriods() {
    periods.replaceChildren(
      ...PERIODS.map(([value, title]) => {
        const button = pill(title, () => choosePeriod(value))
        button.setAttribute('aria-pressed', String(value === period))
        return button
      }),
    )
  }

  function recordingRow(recording) {
    const node = make('div', 'recording')
    const head = make('button', 'row link')
    head.type = 'button'
    head.setAttribute('aria-expanded', String(open.has(recording.name)))
    const label = make('span', 'label', recording.name)
    label.append(make('small', null, when(recording.start)))
    head.append(label, make('span', 'value', recordingState(recording)))
    head.addEventListener('click', () => {
      if (!open.delete(recording.name)) open.add(recording.name)
      drawn = ''
      draw()
    })
    node.append(head)
    if (open.has(recording.name)) {
      const detail = make('div', 'recording-detail')
      detail.append(...(recording.report ? recordingDetail(recording.report) : [quiet('No samples cover this recording yet, or they are older than 2 days.')]))
      node.append(detail)
    }
    return node
  }

  function drawRecorder() {
    const current = running()
    name.hidden = Boolean(current)
    status.hidden = !current
    setText(status, current ? `Recording “${current.name}” for ${length(nowSeconds() - current.start)}` : '')
    setText(action, current ? 'Stop' : 'Start Recording')
    list.hidden = !found?.recordings.length
  }

  function sections(report) {
    if (!report) return [quiet('Nothing was recorded in this period.')]
    return [
      overview(report),
      heading('Memory'),
      memoryCard(report.memory),
      heading('Top Apps'),
      chips(kind, chooseKind),
      topApps(report, kind),
      heading(`Idle Use: ${TITLES[kind]}`),
      ...idleUse(report, kind),
    ]
  }

  function draw(failed) {
    const collects = Boolean(found && found.latest !== null)
    const failure = found?.failure ? `Collection failed: ${found.failure}` : ''
    setText(problem, failed ?? [failure, found?.recordingsProblem].filter(Boolean).join('. '))
    problem.hidden = !problem.textContent
    const stale = collects && nowSeconds() - found.latest > STALE_AFTER
    setText(notice, found && !collects ? 'This device records no usage yet.' : stale ? `The last sample is from ${ago(found.latest)}.` : '')
    notice.hidden = !notice.textContent
    periods.hidden = !collects
    content.hidden = !collects
    const recordable = collects || Boolean(found?.recordings.length)
    for (const node of [recordingHeading, form, list]) node.hidden = !recordable
    if (!found) return
    drawRecorder()
    const view = JSON.stringify([kind, found.report, found.recordings])
    if (view === drawn) return
    drawn = view
    content.replaceChildren(...(collects ? sections(found.report) : []))
    list.replaceChildren(...found.recordings.map(recordingRow))
  }

  const recordingHeading = heading('Recordings')

  return {
    id: 'resources',
    title: 'Resources',
    icon: 'resources',
    colour: 'indigo',
    keywords: 'cpu memory gpu disk network energy power usage idle recording headroom',
    every: 15000,
    mount(section) {
      name.type = 'text'
      name.placeholder = 'Recording name'
      name.setAttribute('aria-label', 'Recording name')
      name.spellcheck = false
      name.autocomplete = 'off'
      action.type = 'submit'
      form.append(name, status, action)
      form.addEventListener('submit', record)
      for (const node of [problem, notice, content, refused]) node.hidden = true
      drawPeriods()
      for (const node of [periods, recordingHeading, form, list]) node.hidden = true
      section.append(periods, problem, notice, content, recordingHeading, form, refused, list)
    },
    refresh,
  }
}
