import { appDetailPage, appTitle, isAppPage } from './app-detail-page.js'
import { forgetIcons } from './app-icons.js'
import { appsPage } from './apps-page.js'
import { deviceNamed, isDevice, onPick, showDevices } from './device-picker.js'
import { diskKindPage } from './disk-kind-page.js'
import { diskPage } from './disk-page.js'
import { badge, element, make, setText } from './elements.js'
import { homePage } from './home-page.js'
import { devices, hostOf, onOpened, openingPage, rememberPage, show } from './host.js'
import { JOB_LOOKS, jobPage } from './job-page.js'
import { jobsOf } from './jobs.js'
import { resourcesPage } from './resources-page.js'
import { systemPage } from './system-page.js'

const TICK_MS = 1000
const FIRST_JOBS_MS = 1500
const THIS_MAC = ''
const JOB_PAGE = 'job-'
const KIND_PAGE = 'disk-'

const nav = element('pages')
const jobLinks = element('job-pages')
const jobsLabel = element('jobs-label')
const noResults = element('no-results')
const search = element('search')
const body = element('body')
const title = element('title')
const back = element('back')
const forward = element('forward')
const offline = element('offline')

const home = homePage({ go })
const contexts = new Map()
const sections = new Map()
const lastRefresh = new Map()
const refreshing = new Set()
const links = new Map()
const scrolls = new Map()
const sessions = new Map()
let trail = []
let at = -1
let current = null
let selected = contextOf(THIS_MAC)
let drawnJobs = ''
let picking = null

const pause = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds))
const sidebarFor = (id) => (id.startsWith(KIND_PAGE) ? 'disk' : isAppPage(id) ? 'apps' : id)

function contextOf(device) {
  if (!contexts.has(device)) {
    const host = hostOf(device)
    const context = { host, jobs: jobsOf(host), go: (id) => go(id, device) }
    context.fixed = [systemPage(context), appsPage(context), diskPage(context), resourcesPage(context)]
    context.pages = new Map([home, ...context.fixed].map((page) => [page.id, page]))
    context.jobs.onChange(() => {
      if (selected === context) drawJobLinks()
      if (current?.context !== context) return
      if (trail[at].id !== current.page.id && pageFor(trail[at].id, context) !== home) present(trail[at], true)
      else current.page.onJobsChange?.()
    })
    contexts.set(device, context)
  }
  return contexts.get(device)
}

function pageTitle(id, { pages, jobs, host }) {
  if (pages.get(id)?.title) return pages.get(id).title
  if (id.startsWith(JOB_PAGE)) return jobs.named(id.slice(JOB_PAGE.length))?.title ?? 'Job'
  return isAppPage(id) ? appTitle(id, host) : id.slice(KIND_PAGE.length)
}

function link(id, label, glyph, colour) {
  const node = make('button', 'page-link')
  node.type = 'button'
  node.dataset.page = id
  node.append(badge(glyph, colour), make('span', 'name', label), make('span', 'mark'))
  node.addEventListener('click', () => go(id))
  links.set(id, node)
  return node
}

function pageFor(id, context) {
  const { pages, jobs } = context
  if (!pages.has(id)) {
    const name = id.slice(id.indexOf('-') + 1)
    if (id.startsWith(JOB_PAGE) && jobs.named(name)) pages.set(id, jobPage(name, context))
    else if (id.startsWith(KIND_PAGE) && name) pages.set(id, diskKindPage(name, context))
    else if (isAppPage(id)) pages.set(id, appDetailPage(id, context))
  }
  return pages.get(id) ?? home
}

function sectionFor(page) {
  if (!sections.has(page)) {
    const section = make('section', 'page')
    section.dataset.page = page.id
    section.hidden = page !== current?.page
    page.mount(section)
    body.append(section)
    sections.set(page, section)
  }
  return sections.get(page)
}

async function refresh(page) {
  if (refreshing.has(page)) return
  refreshing.add(page)
  lastRefresh.set(page, Date.now())
  const section = sectionFor(page)
  try {
    await page.refresh()
  } catch (problem) {
    if (!section.children.length) section.append(make('p', 'quiet', String(problem)))
  } finally {
    refreshing.delete(page)
  }
}

function present({ id, device }, remember, returning = false) {
  if (current) scrolls.set(current.page, body.scrollTop)
  selected = contextOf(device)
  const page = pageFor(id, selected)
  current = { page, context: selected }
  sectionFor(page)
  for (const [shown, section] of sections) section.hidden = shown !== page
  drawTitle()
  drawJobLinks()
  drawDevices()
  for (const [linkId, node] of links) {
    if (linkId === sidebarFor(page.id)) node.setAttribute('aria-current', 'page')
    else node.removeAttribute('aria-current')
  }
  back.disabled = at <= 0
  forward.disabled = at >= trail.length - 1
  body.scrollTop = returning ? (scrolls.get(page) ?? 0) : 0
  if (remember && page.id === id) rememberPage(device, page.id).catch(() => {})
  refresh(page)
}

function drawTitle() {
  const name = pageTitle(current.page.id, current.context)
  setText(title, name)
  document.title = `${name}, Workstation Settings`
}

async function go(id, device = selected.host.device) {
  const context = contextOf(device)
  if (current && id === current.page.id && context === selected) return
  if (id.startsWith(JOB_PAGE) && !context.jobs.all().length) await Promise.race([context.jobs.refresh(), pause(FIRST_JOBS_MS)])
  trail = [...trail.slice(0, at + 1), { id, device }]
  at = trail.length - 1
  present(trail[at], true)
}

function step(by) {
  const next = at + by
  if (next < 0 || next >= trail.length) return
  at = next
  present(trail[at], true, true)
}

async function pick(device) {
  const { jobs } = contextOf(device)
  const id = current.page.id
  picking = device
  if (id.startsWith(JOB_PAGE)) {
    await Promise.race([jobs.refresh(), pause(FIRST_JOBS_MS)])
    if (picking !== device) return
    picking = null
    go(jobs.named(id.slice(JOB_PAGE.length)) ? id : 'system', device)
  } else {
    picking = null
    go(sidebarFor(id), device)
  }
}

function matches(node, words) {
  const query = search.value.trim().toLowerCase()
  return !query || `${node.textContent} ${words}`.toLowerCase().includes(query)
}

function filter() {
  let anyJob = false
  for (const page of [home, ...selected.fixed]) links.get(page.id).hidden = !matches(links.get(page.id), page.keywords)
  for (const job of selected.jobs.all()) {
    const node = links.get(`${JOB_PAGE}${job.name}`)
    node.hidden = !matches(node, `job ${job.name} ${job.schedule}`)
    anyJob ||= !node.hidden
  }
  jobsLabel.hidden = !anyJob
  noResults.hidden = [...links.values()].some((node) => !node.hidden)
}

function drawJobLinks() {
  const jobs = selected.jobs.all()
  const wanted = JSON.stringify([selected.host.device, jobs.map((job) => [job.name, job.title])])
  if (wanted !== drawnJobs) {
    drawnJobs = wanted
    for (const node of jobLinks.querySelectorAll('.page-link')) links.delete(node.dataset.page)
    jobLinks.replaceChildren(
      ...jobs.map((job) => {
        const [glyph, colour] = JOB_LOOKS[job.name] ?? ['job', 'gray']
        return link(`${JOB_PAGE}${job.name}`, job.title, glyph, colour)
      }),
    )
    if (current) links.get(sidebarFor(current.page.id))?.setAttribute('aria-current', 'page')
    filter()
  }
  for (const job of jobs) links.get(`${JOB_PAGE}${job.name}`).dataset.phase = job.phase
  jobsLabel.title = selected.jobs.problem() ?? ''
  if (current?.page.id.startsWith(JOB_PAGE)) drawTitle()
}

async function startOver(device) {
  const old = contextOf(device)
  const isShown = current?.context === old
  forgetIcons(device)
  contexts.delete(device)
  const fresh = contextOf(device)
  await fresh.jobs.refresh()
  if (isShown && current.context === old) {
    const page = pageFor(trail[at].id, fresh)
    if (page !== home) {
      sectionFor(page).hidden = true
      await refresh(page)
      scrolls.set(page, body.scrollTop)
    }
    if (current.context === old) present(trail[at], false, true)
  } else if (selected === old) {
    selected = fresh
  }
  for (const page of old.pages.values()) {
    if (page === home) continue
    sections.get(page)?.remove()
    sections.delete(page)
  }
  refresh(home)
}

async function followSessions(known) {
  for (const { id, state, session } of known) {
    if (state !== 'connected' || sessions.get(id) === session) continue
    if ([...contextOf(id).pages.values()].some((page) => page.isBusy?.())) continue
    const isFirst = !sessions.has(id)
    sessions.set(id, session)
    if (!isFirst) await startOver(id)
  }
}

async function readDevices() {
  const known = await devices()
  await followSessions(known)
  showDevices(known, picking ?? selected.host.device)
  if (!isDevice(selected.host.device)) go('home', THIS_MAC)
  drawDevices()
}

function drawDevices() {
  const device = deviceNamed(selected.host.device)
  if (device && picking === null) element('device').value = device.id
  const problem = current && current.page !== home && device?.state === 'offline' ? `${device.name} is unavailable: ${device.problem}` : ''
  setText(offline, problem)
  offline.hidden = !problem
}

function drawHomeMark() {
  const count = home.urgentItems()
  const mark = links.get('home').querySelector('.mark')
  setText(mark, count ? String(count) : '')
}

function moveSelection(by) {
  const visible = [...nav.querySelectorAll('.page-link:not([hidden])')]
  const index = visible.indexOf(links.get(current && sidebarFor(current.page.id)))
  const next = visible[Math.min(visible.length - 1, Math.max(0, index + by))]
  if (!next) return
  go(next.dataset.page)
  next.focus()
}

function keys(event) {
  const command = event.metaKey && !event.ctrlKey && !event.altKey
  if (command && event.key === 'f') {
    event.preventDefault()
    search.focus()
    search.select()
  } else if (command && event.key === '[') {
    event.preventDefault()
    step(-1)
  } else if (command && event.key === ']') {
    event.preventDefault()
    step(1)
  } else if (event.target === search && event.key === 'Escape' && search.value) {
    search.value = ''
    filter()
  } else if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && (nav.contains(event.target) || event.target === search)) {
    event.preventDefault()
    moveSelection(event.key === 'ArrowDown' ? 1 : -1)
  }
}

async function tick(finished) {
  await pause(TICK_MS)
  if (document.hidden || !current) return finished
  selected.jobs.refresh()
  await readDevices()
  const now = selected.host.device + selected.jobs.finishedMoments()
  const due = (page) => page.every !== null && (now !== finished || Date.now() - (lastRefresh.get(page) ?? 0) >= page.every)
  for (const page of new Set([current.page, home])) if (due(page)) refresh(page)
  drawHomeMark()
  return now
}

async function openRemembered() {
  const { device, page } = await openingPage()
  await go(page, isDevice(device) ? device : THIS_MAC)
}

const addLink = (page, before) => nav.insertBefore(link(page.id, page.title, page.icon, page.colour), before)
addLink(home, element('device-picker'))
for (const page of selected.fixed) addLink(page, jobsLabel)
search.addEventListener('input', filter)
back.addEventListener('click', () => step(-1))
forward.addEventListener('click', () => step(1))
onPick(pick)
document.addEventListener('keydown', keys)
document.addEventListener('contextmenu', (event) => event.preventDefault())
document.addEventListener('visibilitychange', () => document.hidden || (current && refresh(current.page)))
window.addEventListener('focus', () => current && refresh(current.page))

await readDevices()
await selected.jobs.refresh()
await openRemembered()
await refresh(home)
drawHomeMark()
await onOpened(openRemembered)
await show()
let finished = ''
for (;;) finished = await tick(finished).catch(() => finished)
