import { appImage } from './app-icons.js'
import { badge, card, icon, make } from './elements.js'
import { appInventory } from './host.js'

export const SOURCES = [
  ['undeclared', 'Not Declared', 'Not in the configuration. Declare them or remove them.'],
  ['home-manager', 'Home Manager', null],
  ['home-activation', 'Home Manager Activation', 'Named by a Home Manager activation step.'],
  ['nix-darwin', 'nix-darwin', null],
  ['cask', 'Homebrew Casks', null],
  ['app-store', 'Mac App Store', 'Declared through an App Store check.'],
  ['xcodes', 'xcodes', "Pinned Xcode from Apple's developer downloads."],
  ['check', 'Declared by a Check', 'A check in the configuration confirms it is installed.'],
  ['built-in', 'Built In', 'Part of macOS.'],
]

const FRESH_MS = 60000

let latest = null

export async function loadInventory() {
  latest = { at: Date.now(), inventory: await appInventory() }
  return latest.inventory
}

export async function inventoryNow() {
  return !latest || Date.now() - latest.at > FRESH_MS ? loadInventory() : latest.inventory
}

function fileRow(file) {
  const node = make('div', 'row merged-file')
  const slash = file.path.lastIndexOf('/')
  const label = make('span', 'label', file.path.slice(slash + 1))
  label.append(make('small', null, file.path.slice(0, slash)))
  node.append(label)
  if (file.found) node.append(icon('check', 'found'))
  else node.append(make('span', 'state', 'Not found'))
  node.title = file.found ? 'The file exists' : 'The app has not written this file yet'
  return node
}

export function mergeCard(merge, onward) {
  const head = make(onward ? 'button' : 'div', onward ? 'row merge-head link' : 'row merge-head')
  head.append(merge.app ? appImage(merge.app.path, 32) : badge('settings', 'gray', 'badge medium'))
  const who = make('span', 'label', merge.app?.name ?? merge.name)
  const files = merge.files.length === 1 ? '1 file' : `${merge.files.length} files`
  who.append(make('small', null, merge.app && merge.app.name.toLowerCase() !== merge.name ? `${merge.name}, ${files}` : files))
  head.append(who)
  if (onward) {
    head.type = 'button'
    head.append(icon('chevron', 'chevron'))
    head.addEventListener('click', onward)
  }
  return card(head, ...merge.files.map(fileRow))
}
