import { refreshDisk } from './disk-section.js'
import { onOpened, requestedTask, show } from './host.js'
import { focusTask, refreshTasks } from './tasks-section.js'

const REFRESH_MS = 1000

const links = [...document.querySelectorAll('nav button')]

function go(section) {
  for (const link of links) {
    const current = link.dataset.section === section
    document.getElementById(link.dataset.section).hidden = !current
    if (current) link.setAttribute('aria-current', 'page')
    else link.removeAttribute('aria-current')
  }
}

async function goToRequestedTask() {
  const request = await requestedTask()
  if (!request) return
  await refreshTasks()
  go('tasks')
  focusTask(request.name)
}

const nextRefresh = () => new Promise((resolve) => setTimeout(resolve, REFRESH_MS))

async function keepFresh(finished) {
  for (;;) {
    await nextRefresh()
    if (document.hidden) continue
    const now = await refreshTasks()
    if (now !== finished) await refreshDisk()
    finished = now
  }
}

for (const link of links) link.addEventListener('click', () => go(link.dataset.section))
document.addEventListener('visibilitychange', () => document.hidden || refreshDisk())
document.addEventListener('contextmenu', (event) => event.preventDefault())

go('disk')
const [finished] = await Promise.all([refreshTasks(), refreshDisk()])
await onOpened(() => Promise.all([refreshDisk(), goToRequestedTask()]))
await goToRequestedTask()
await show()
keepFresh(finished)
