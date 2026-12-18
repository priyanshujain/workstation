export const element = (id) => document.getElementById(id)

export function make(tag, className, text) {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text !== undefined && text !== null) node.textContent = text
  return node
}

export function setText(node, text) {
  if (node.textContent !== text) node.textContent = text
}

export function setLabel(button, label) {
  if (button.title === label) return
  button.title = label
  button.setAttribute('aria-label', label)
}

export function icon(name, className) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.setAttribute('aria-hidden', 'true')
  if (className) svg.setAttribute('class', className)
  const use = document.createElementNS('http://www.w3.org/2000/svg', 'use')
  use.setAttribute('href', `#icon-${name}`)
  svg.append(use)
  return svg
}

export function badge(name, colour, className = 'badge') {
  const node = make('span', className)
  node.dataset.colour = colour
  node.append(icon(name))
  return node
}

export const heading = (text) => make('h2', null, text)

export function card(...rows) {
  const node = make('div', 'card')
  node.append(...rows.filter(Boolean))
  return node
}

function labelled(label, note) {
  const node = make('span', 'label', label)
  if (note) node.append(make('small', null, note))
  return node
}

export function row(label, value, note) {
  const node = make('div', 'row')
  node.append(labelled(label, note))
  if (value instanceof Node) node.append(value)
  else if (value !== undefined && value !== null) node.append(make('span', 'value', value))
  return node
}

export const code = (text) => make('code', 'command', text)

export const quiet = (text) => make('p', 'quiet', text)

export function link(text, value, onClick) {
  const node = make('button', 'row link')
  node.type = 'button'
  node.append(make('span', 'label', text), make('span', 'value', value), icon('chevron', 'chevron'))
  node.addEventListener('click', onClick)
  return node
}

export function pill(text, onClick) {
  const node = make('button', 'pill', text)
  node.type = 'button'
  node.addEventListener('click', onClick)
  return node
}
