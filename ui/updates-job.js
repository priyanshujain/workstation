import { card, heading, make, pill, quiet, row } from './elements.js'
import { ago, when } from './time-text.js'

const SERIOUS = 7
const SHOWN_IDS = 3

function someIds(ids) {
  const shown = ids.slice(0, SHOWN_IDS).join(', ')
  return ids.length > SHOWN_IDS ? `${shown} and ${ids.length - SHOWN_IDS} more` : shown
}

function part(title, found, draw, upToDate, amount = (items) => items.length) {
  if ('error' in found) return [heading(title), card(quiet(found.error))]
  const header = heading(title)
  if (found.items.length) header.append(make('span', 'count', String(amount(found.items))))
  const skipped = (found.skipped ?? []).map((reason) => quiet(`Not checked: ${reason}`))
  const nothing = skipped.length ? 'Some checks did not run.' : upToDate
  const body = found.items.length ? card(...found.items.map(draw)) : card(quiet(nothing))
  return [header, body, ...skipped]
}

const keeping = (found, choose) => ('items' in found ? { ...found, items: choose(found.items) } : found)

function vulnerability(entry) {
  const node = row(`${entry.package} ${entry.version}`, null, [someIds(entry.ids), entry.description].filter(Boolean).join('. '))
  const score = make('span', 'tag', entry.severity === null ? 'Unrated' : entry.severity.toFixed(1))
  if (entry.severity >= SERIOUS) score.classList.add('danger')
  node.append(score)
  return node
}

const SERIOUS_WORDS = ['critical', 'high']

function advisory(host, entry) {
  const fixed = entry.waiting_on ? `Waiting on ${entry.waiting_on}` : entry.fixed ? `Fixed in ${entry.fixed}` : entry.fix_unknown ? 'Fix not confirmed' : 'No fix released yet'
  const node = row(`${entry.name} ${entry.installed}`, null, [fixed, someIds(entry.ids)].join('. '))
  const severity = (entry.severity ?? '').trim().toLowerCase()
  const score = make('span', 'tag', severity ? `${severity[0].toUpperCase()}${severity.slice(1)}` : 'Unrated')
  if (SERIOUS_WORDS.includes(severity)) score.classList.add('danger')
  node.append(score, pill('Advisory', () => host.openAdvisory(entry.url).catch(() => {})))
  return node
}

const shortCommit = (commit) => commit.slice(0, 7)

const noted = (...notes) => notes.filter(Boolean).join('. ')

const change = (entry) => row(entry.title, null, noted(entry.detail.replace(/\.$/, ''), entry.action))

const input = (entry) => row(entry.name, 'Behind', noted(`${shortCommit(entry.locked)} to ${shortCommit(entry.latest)}`, entry.action))

const isSnapshot = (entry) => entry.name === 'pacman.snapshot'

const outdated = (entry) => row(isSnapshot(entry) ? 'Pacman snapshot' : entry.name, entry.latest, noted(`${isSnapshot(entry) ? 'This machine uses' : 'Installed'} ${entry.installed}`, entry.action))

const distinctPackages = (items) => new Set(items.map((entry) => entry.package)).size

const bySeverity = (found) => keeping(found, (items) => [...items].sort((a, b) => (b.severity ?? -1) - (a.severity ?? -1)))

export const updatesExtras = ({ host }) => {
  let holder
  let shown = ''
  return {
    mount(target) {
      holder = target
    },
    async refresh() {
      const report = await host.updatesReport()
      const view = JSON.stringify([report, report && [report.checked_at, report.pending_checked_at ?? report.checked_at].map(ago)])
      if (view === shown) return
      shown = view
      if (!report) {
        holder.replaceChildren(heading('Report'), card(quiet('No report yet. Run Updates to check.')))
        return
      }
      const behind = keeping(report.inputs, (items) => items.filter((entry) => !entry.current))
      const pendingAt = report.pending_checked_at ?? report.checked_at
      holder.replaceChildren(
        quiet(`Inputs and packages checked ${ago(pendingAt)}, ${when(pendingAt)}.`),
        ...(report.configuration ? part('Configuration', report.configuration, change, 'This machine runs the current configuration.') : []),
        ...part('Security Advisories', report.advisories, (entry) => advisory(host, entry), 'No advisories for installed tools.'),
        ...part('Flake Inputs', behind, input, 'Every input this machine uses is up to date.'),
        ...part('Packages', report.packages, outdated, 'Every package is up to date.'),
        ...part('Nix Packages Matching CVEs', bySeverity(report.vulnerabilities), vulnerability, 'No Nix package matches a known CVE.', distinctPackages),
        quiet('vulnix matches by package name, so many of these belong to unrelated projects.'),
        quiet(`Advisories and CVEs checked ${ago(report.checked_at)}, ${when(report.checked_at)}.`),
      )
    },
  }
}
