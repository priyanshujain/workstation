import { appDetailPage, appTitle, isAppPage } from './app-detail-page.js'
import { appsPage } from './apps-page.js'
import { diskKindPage } from './disk-kind-page.js'
import { diskPage } from './disk-page.js'
import { badge, element, make, setText } from './elements.js'
import { homePage, urgentItems } from './home-page.js'
import { onOpened, openingPage, rememberPage, show } from './host.js'
import { JOB_LOOKS, jobPage } from './job-page.js'
import { allJobs, finishedMoments, jobsProblem, onJobsChange, refreshJobs } from './jobs.js'
import { systemPage } from './system-page.js'

const TICK_MS = 1000
const FIXED = [homePage, systemPage, appsPage, diskPage]

const nav = element('pages')
const jobLinks = element('job-pages')
const jobsLabel = element('jobs-label')
const noResults = element('no-results')
const search = element('search')
const body = element('body')
const title = element('title')
const back = element('back')
const forward = element('forward')

const pages = new Map(FIXED.map((page) => [page.id, page]))
const sections = new Map()
const lastRefresh = new Map()
const refreshing = new Set()
const links = new Map()
const scrolls = new Map()
let trail = []
let at = -1
let current = null

const KIND_PAGE = 'disk-'
const pageTitle = (id) => pages.get(id)?.title ?? allJobs().find((job) => `job-${job.name}` === id)?.title ?? (id.startsWith(KIND_PAGE) ? id.slice(KIND_PAGE.length) : isAppPage(id) ? appTitle(id) : 'Home')
const sidebarFor = (id) => (id.startsWith(KIND_PAGE) ? 'disk' : isAppPage(id) ? 'apps' : id)

function link(id, label, glyph, colour) {
  const node = make('button', 'page-link')
  node.type = 'button'
  node.dataset.page = id
  node.append(badge(glyph, colour), make('span', 'name', label), make('span', 'mark'))
  node.addEventListener('click', () => go(id))
  links.set(id, node)
  return node
}

function pageFor(id) {
  if (!pages.has(id) && id.startsWith('job-')) {
    const name = id.slice(4)
    if (!allJobs().some((job) => job.name === name)) return null
    const page = jobPage(name, go)
    pages.set(id, page)
  }
  if (!pages.has(id) && id.startsWith(KIND_PAGE) && id.length > KIND_PAGE.length) pages.set(id, diskKindPage(id.slice(KIND_PAGE.length)))
  if (!pages.has(id) && isAppPage(id)) pages.set(id, appDetailPage(id, go))
  return pages.get(id) ?? null
}

function sectionFor(page) {
  if (!sections.has(page.id)) {
    const section = make('section', 'page')
    section.dataset.page = page.id
    page.mount(section, go)
    body.append(section)
    sections.set(page.id, section)
  }
  return sections.get(page.id)
}

async function refresh(page) {
  if (refreshing.has(page.id)) return
  refreshing.add(page.id)
  lastRefresh.set(page.id, Date.now())
  try {
    await page.refresh()
  } catch (problem) {
    const section = sections.get(page.id)
    if (section && !section.children.length) section.append(make('p', 'quiet', String(problem)))
  } finally {
    refreshing.delete(page.id)
  }
}

function present(id, remember, returning = false) {
  if (current) scrolls.set(current.id, body.scrollTop)
  const page = pageFor(id) ?? homePage
  current = page
  for (const [pageId, section] of sections) section.hidden = pageId !== page.id
  sectionFor(page).hidden = false
  setText(title, pageTitle(page.id))
  document.title = `${pageTitle(page.id)}, Workstation Settings`
  for (const [linkId, node] of links) {
    if (linkId === sidebarFor(page.id)) node.setAttribute('aria-current', 'page')
    else node.removeAttribute('aria-current')
  }
  back.disabled = at <= 0
  forward.disabled = at >= trail.length - 1
  body.scrollTop = returning ? (scrolls.get(page.id) ?? 0) : 0
  if (remember) rememberPage(page.id).catch(() => {})
  refresh(page)
}

function go(id) {
  if (current && id === current.id) return
  trail = [...trail.slice(0, at + 1), id]
  at = trail.length - 1
  present(id, true)
}

function step(by) {
  const next = at + by
  if (next < 0 || next >= trail.length) return
  at = next
  present(trail[at], true, true)
}

function matches(node, words) {
  const query = search.value.trim().toLowerCase()
  return !query || `${node.textContent} ${words}`.toLowerCase().includes(query)
}

function filter() {
  let anyJob = false
  for (const page of FIXED) links.get(page.id).hidden = !matches(links.get(page.id), page.keywords)
  for (const job of allJobs()) {
    const node = links.get(`job-${job.name}`)
    node.hidden = !matches(node, `job ${job.name} ${job.schedule}`)
    anyJob ||= !node.hidden
  }
  jobsLabel.hidden = !anyJob
  noResults.hidden = [...links.values()].some((node) => !node.hidden)
}

function drawJobLinks() {
  const jobs = allJobs()
  const wanted = jobs.map((job) => `job-${job.name}`)
  const have = [...jobLinks.querySelectorAll('.page-link')].map((node) => node.dataset.page)
  if (wanted.join() !== have.join()) {
    for (const id of have) links.delete(id)
    jobLinks.replaceChildren(
      ...jobs.map((job) => {
        const [glyph, colour] = JOB_LOOKS[job.name] ?? ['job', 'gray']
        return link(`job-${job.name}`, job.title, glyph, colour)
      }),
    )
    if (current) links.get(sidebarFor(current.id))?.setAttribute('aria-current', 'page')
    filter()
  }
  for (const job of jobs) links.get(`job-${job.name}`).dataset.phase = job.phase
  jobsLabel.title = jobsProblem() ?? ''
  if (current?.id.startsWith('job-')) setText(title, pageTitle(current.id))
}

function drawHomeMark() {
  const count = urgentItems()
  const mark = links.get('home').querySelector('.mark')
  setText(mark, count ? String(count) : '')
}

function moveSelection(by) {
  const visible = [...nav.querySelectorAll('.page-link:not([hidden])')]
  const index = visible.indexOf(links.get(current && sidebarFor(current.id)))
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
  await new Promise((resolve) => setTimeout(resolve, TICK_MS))
  if (document.hidden || !current) return finished
  await refreshJobs()
  const now = finishedMoments()
  const due = (page) => page.every !== null && (now !== finished || Date.now() - (lastRefresh.get(page.id) ?? 0) >= page.every)
  for (const page of new Set([current, homePage])) if (due(page)) refresh(page)
  drawHomeMark()
  return now
}

for (const page of FIXED) nav.insertBefore(link(page.id, page.title, page.icon, page.colour), jobsLabel)
FIXED.forEach((page) => sectionFor(page))
onJobsChange(() => {
  drawJobLinks()
  current?.onJobsChange?.()
})
search.addEventListener('input', filter)
back.addEventListener('click', () => step(-1))
forward.addEventListener('click', () => step(1))
document.addEventListener('keydown', keys)
document.addEventListener('contextmenu', (event) => event.preventDefault())
document.addEventListener('visibilitychange', () => document.hidden || (current && refresh(current)))
window.addEventListener('focus', () => current && refresh(current))

await refreshJobs()
drawJobLinks()
go(await openingPage())
await refresh(homePage)
drawHomeMark()
await onOpened(async () => go(await openingPage()))
await show()
let finished = finishedMoments()
for (;;) finished = await tick(finished)
