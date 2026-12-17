export const element = (id) => document.getElementById(id)

export const fromTemplate = (id) => element(id).content.firstElementChild.cloneNode(true)

export function setText(node, text) {
  if (node.textContent !== text) node.textContent = text
}

export function setLabel(button, label) {
  if (button.title === label) return
  button.title = label
  button.setAttribute('aria-label', label)
}

export function setIcon(node, name) {
  const use = node.querySelector('use')
  if (use.getAttribute('href') !== `#icon-${name}`) use.setAttribute('href', `#icon-${name}`)
}
