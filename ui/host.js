const { invoke } = window.__TAURI__.core
const { listen } = window.__TAURI__.event

export const onOpened = (handler) => listen('opened', handler)
export const requestedTask = () => invoke('requested_task')
export const show = () => invoke('show')

export const diskUsage = () => invoke('disk_usage')
export const taskRows = () => invoke('task_rows')
export const runTask = (name) => invoke('run_task', { name })
export const showLog = (name) => invoke('show_log', { name })
export const openFullDiskAccess = () => invoke('open_full_disk_access')
