import { card, heading, make, quiet, row } from './elements.js'
import { OUTCOME_WORDS, outcomeOf } from './jobs.js'
import { ago, span, when } from './time-text.js'

function setRow(set) {
  const node = make('div', 'row stacked')
  const label = make('span', 'label', set.name)
  label.append(make('small', 'mono', set.path))
  if (set.filters.length) label.append(make('small', null, `Filters: ${set.filters.join(', ')}`))
  node.append(label, make('span', 'value', set.receiveOnly ? 'Received only' : 'Backed up'))
  return node
}

function lastRun(job, runs) {
  const [last] = runs
  if (!last) return row('Last run', job.since ? ago(job.since) : 'Never')
  const result = OUTCOME_WORDS[outcomeOf(last)]
  return row('Last run', `${result} ${ago(last.finished)}`, `${when(last.started)}, took ${span(Math.max(0, last.finished - last.started))}`)
}

export const backupExtras = ({ host }) => {
  let holder
  let shown = ''
  return {
    mount(target) {
      holder = target
    },
    async refresh(job, runs) {
      const backup = await host.backupSets()
      const view = JSON.stringify([backup, runs[0], job.since])
      if (view === shown) return
      shown = view
      if (backup.problem) {
        holder.replaceChildren(heading('Sets'), card(quiet(backup.problem)))
        return
      }
      holder.replaceChildren(
        heading('Destination'),
        card(row('Copies go to', backup.destination ?? 'Not set up'), lastRun(job, runs)),
        heading('Sets'),
        backup.sets.length ? card(...backup.sets.map(setRow)) : card(quiet('No backup sets are declared.')),
      )
    },
  }
}
