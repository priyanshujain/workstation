const { invoke } = window.__TAURI__.core
const { listen } = window.__TAURI__.event

export const onOpened = (handler) => listen('opened', handler)
export const openingPage = () => invoke('opening_page')
export const rememberPage = (page) => invoke('remember_page', { page })
export const show = () => invoke('show')

export const actionItems = () => invoke('action_items')
export const systemInfo = () => invoke('system_info')
export const appInventory = () => invoke('app_inventory')
export const diskUsage = () => invoke('disk_usage')
export const openTabs = () => invoke('open_tabs')
export const displays = () => invoke('displays')
export const backupSets = () => invoke('backup_sets')
export const updatesReport = () => invoke('updates_report')

export const taskRows = () => invoke('task_rows')
export const runHistory = (name) => invoke('run_history', { name })
export const runTask = (name) => invoke('run_task', { name })
export const showLog = (name) => invoke('show_log', { name })
export const openAdvisory = (url) => invoke('open_advisory', { url })
export const openFullDiskAccess = () => invoke('open_full_disk_access')
export const appIcon = (path, size) => invoke('app_icon', { path, size })
export const appDetail = (key) => invoke('app_detail', { key })
export const diskKind = (name) => invoke('disk_kind', { name })
export const cleanDisk = (kind, paths) => invoke('clean_disk', { kind, paths })
export const onCleanProgress = (handler) => listen('disk-clean-progress', (event) => handler(event.payload))
