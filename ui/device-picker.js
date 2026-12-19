import { element, make } from './elements.js'

const STATE_WORDS = { connecting: 'connecting…', offline: 'unavailable' }

const holder = element('device-picker')
const picker = element('device')
let known = []
let shown = ''

export const isDevice = (id) => known.some((device) => device.id === id)
export const deviceNamed = (id) => known.find((device) => device.id === id)

export function showDevices(devices, selected) {
  known = devices
  const view = JSON.stringify(devices.map(({ id, name, state }) => [id, name, state]))
  if (view !== shown) {
    shown = view
    picker.replaceChildren(
      ...devices.map((device) => {
        const note = STATE_WORDS[device.state]
        const option = make('option', null, note ? `${device.name} (${note})` : device.name)
        option.value = device.id
        return option
      }),
    )
  }
  holder.hidden = devices.length < 2
  picker.value = selected
}

export const onPick = (handler) => picker.addEventListener('change', () => handler(picker.value))
