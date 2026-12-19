import { VERDICTS } from './disk-page.js'
import { badge, card, heading, make, quiet, row, setText } from './elements.js'
import { onCleanProgress } from './host.js'
import { ago } from './time-text.js'

const SHORT_LIST = 20
const STATE_WORDS = { gone: 'Already gone', kept: 'Not offered', busy: 'In use', admin: 'Needs admin', recent: 'Too recent' }

let reportProgress = () => {}
onCleanProgress((text) => reportProgress(text))

function cleanButton(label, onClick) {
  const node = make('button', 'pill clean', label)
  node.type = 'button'
  node.addEventListener('click', onClick)
  return node
}

export function diskKindPage(name, { host }) {
  let section
  let summary
  let notice
  let rest
  let shown = ''
  let showAll = false
  let cleaning = false
  let kind = null

  function summaryCard(found, ready) {
    const node = make('div', 'card padded kind-summary')
    const top = make('div', 'headline')
    const verdict = make('span', 'tag verdict-tag', VERDICTS[found.verdict] ?? found.verdict)
    verdict.dataset.verdict = found.verdict
    top.append(make('span', 'free', found.size.text), verdict)
    node.append(top, make('p', 'comes-back', found.comesBack), ...found.notes.map((note) => make('p', 'muted small', note)), make('p', 'muted small', `Measured ${ago(found.measured)}`))
    if (ready.length) {
      const foot = make('div', 'kind-actions')
      foot.append(
        make('span', 'muted', `A clean frees about ${found.ready.text}${ready.length > 1 ? ` in ${ready.length} folders` : ''}.`),
        cleanButton('Clean All…', () => clean(ready.map((path) => path.path))),
      )
      node.append(foot)
    }
    return node
  }

  function pathRow(path) {
    const node = make('div', 'row folder')
    node.dataset.state = path.state
    const label = make('span', 'label', path.label)
    if (path.shown) label.append(make('small', 'mono', path.shown), make('small', null, path.lastUsed ? `Last used ${ago(path.lastUsed)}` : 'Last use unknown'))
    if (path.reason && path.state !== 'ready') label.append(make('small', 'reason', path.reason))
    node.append(label, make('span', 'value amount', path.size.text))
    if (path.state === 'ready') node.append(cleanButton('Clean…', () => clean([path.path])))
    else if (kind.verdict === 'safe') node.append(make('span', 'tag', STATE_WORDS[path.state] ?? path.state))
    return node
  }

  function folders(found) {
    if (!found.paths.length) return []
    const list = showAll ? found.paths : found.paths.slice(0, SHORT_LIST)
    const header = heading(found.paths.some((path) => path.shown) ? 'Folders' : 'What Is Cleaned')
    header.append(make('span', 'count', String(found.paths.length)))
    const parts = [header, card(...list.map(pathRow))]
    if (found.paths.length > SHORT_LIST) {
      const more = make('button', 'inline-link more', showAll ? 'Show Fewer' : `Show All ${found.paths.length} Folders`)
      more.type = 'button'
      more.addEventListener('click', () => {
        showAll = !showAll
        draw()
      })
      parts.push(more)
    }
    return parts
  }

  function owners(found) {
    if (found.paths.length || !found.owners.length) return []
    return [heading('Largest'), card(...found.owners.map((owner) => row(owner.name, owner.size.text)))]
  }

  function draw() {
    const ready = kind.paths.filter((path) => path.state === 'ready')
    summary.replaceChildren(summaryCard(kind, cleaning ? [] : ready))
    rest.replaceChildren(
      ...owners(kind),
      ...folders(kind),
      ...(kind.verdict === 'safe' && kind.paths.length && !ready.length && !cleaning ? [quiet('Nothing here can be cleaned right now. Each folder says why.')] : []),
    )
    for (const button of section.querySelectorAll('.clean')) button.disabled = cleaning
  }

  function progress(text) {
    const node = make('div', 'card padded working')
    node.append(make('span', 'spinner'), make('span', 'label', text))
    notice.replaceChildren(node)
    notice.hidden = false
  }

  function outcomeRows(list, className) {
    return list.map((entry) => {
      const node = row(entry.path, null, entry.detail)
      node.classList.add(className)
      return node
    })
  }

  function result(outcome) {
    if (outcome.cancelled) {
      notice.hidden = true
      return
    }
    const head = make('div', 'row result-head')
    const cleanedCount = outcome.cleaned.length
    const freed = cleanedCount ? `Freed ${outcome.freed.text}` : 'Nothing cleaned'
    const parts = [cleanedCount ? `Cleaned ${cleanedCount === 1 ? '1 item' : `${cleanedCount} items`}.` : '']
    if (outcome.failed.length) parts.push(`${outcome.failed.length} failed.`)
    if (outcome.skipped.length) parts.push(`${outcome.skipped.length} skipped.`)
    if (outcome.gone.length) parts.push(`${outcome.gone.length} already gone.`)
    const good = cleanedCount && !outcome.failed.length
    const text = make('span', 'label', freed)
    text.append(make('small', null, parts.filter(Boolean).join(' ')))
    head.append(badge(good ? 'check' : 'alert', good ? 'green' : 'orange'), text)
    const gone = outcome.gone.map((path) => ({ path, detail: 'Already gone before the clean started' }))
    notice.replaceChildren(card(head, ...outcomeRows(outcome.failed, 'failed'), ...outcomeRows(outcome.skipped, 'skipped'), ...outcomeRows(gone, 'skipped')))
    notice.hidden = false
  }

  async function clean(paths) {
    if (cleaning) return
    cleaning = true
    reportProgress = (text) => cleaning && progress(text)
    progress('Getting ready…')
    draw()
    try {
      result(await host.cleanDisk(name, paths))
    } catch (problem) {
      const node = make('p', 'message', String(problem))
      notice.replaceChildren(node)
      notice.hidden = false
    } finally {
      cleaning = false
      shown = ''
      await load()
    }
  }

  async function load() {
    const found = await host.diskKind(name)
    const view = JSON.stringify(found)
    if (view === shown) return
    shown = view
    kind = found
    draw()
  }

  return {
    id: `disk-${name}`,
    every: null,
    isBusy: () => cleaning,
    mount(target) {
      section = target
      summary = make('div')
      notice = make('div', 'notice')
      notice.hidden = true
      rest = make('div')
      section.append(summary, notice, rest)
    },
    async refresh() {
      if (cleaning) return
      try {
        await load()
        if (notice.dataset.problem) notice.hidden = true
        delete notice.dataset.problem
      } catch (problem) {
        notice.dataset.problem = 'yes'
        notice.replaceChildren(make('p', 'message', String(problem)))
        notice.hidden = false
      }
    },
  }
}
