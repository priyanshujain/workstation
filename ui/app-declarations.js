import { appImage } from './app-icons.js'
import { badge, card, icon, make } from './elements.js'

export const SOURCES = [
  ['undeclared', 'Not Declared', 'Not in the configuration. Declare them or remove them.'],
  ['missing', 'Not Installed', 'Declared, but not installed. Run wsctl apply.'],
  ['unchecked', 'Installed', 'Run wsctl apply once to compare these with the configuration.'],
  ['home-manager', 'Home Manager', null],
  ['pacman', 'pacman', null],
  ['aur', 'AUR', null],
  ['home-activation', 'Home Manager Activation', 'Named by a Home Manager activation step.'],
  ['nix-darwin', 'nix-darwin', null],
  ['cask', 'Homebrew Casks', null],
  ['formula', 'Homebrew', null],
  ['app-store', 'Mac App Store', 'Declared through an App Store check.'],
  ['xcodes', 'xcodes', "Pinned Xcode from Apple's developer downloads."],
  ['check', 'Declared by a Check', 'A check in the configuration confirms it is installed.'],
  ['dependency', 'Installed as a Dependency', 'Another package brought these in.'],
  ['built-in', 'Built In', 'Part of macOS.'],
]

export const sourceOf = (app) => SOURCES.find(([source]) => source === app.source) ?? [app.source, app.source, null]

const FRESH_MS = 60000

const latest = new Map()

export async function loadInventory(host) {
  const inventory = await host.appInventory()
  latest.set(host.device, { at: Date.now(), inventory })
  return inventory
}

export const inventorySeen = (host) => latest.get(host.device)?.inventory

export async function inventoryNow(host) {
  const known = latest.get(host.device)
  return !known || Date.now() - known.at > FRESH_MS ? loadInventory(host) : known.inventory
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

export function mergeCard(host, merge, onward) {
  const head = make(onward ? 'button' : 'div', onward ? 'row merge-head link' : 'row merge-head')
  head.append(merge.app ? appImage(host, merge.app.icon, 32, 'app-icon', merge.app.name) : badge('settings', 'gray', 'badge medium'))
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
