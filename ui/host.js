const { invoke } = window.__TAURI__.core
const { listen } = window.__TAURI__.event

export const onOpened = (handler) => listen('opened', handler)
export const openingPage = () => invoke('opening_page')
export const rememberPage = (device, page) => invoke('remember_page', { place: { device, page } })
export const show = () => invoke('show')
export const devices = () => invoke('devices')
export const openFullDiskAccess = () => invoke('open_full_disk_access')
export const onCleanProgress = (handler) => listen('disk-clean-progress', (event) => handler(event.payload))

export function hostOf(device) {
  const ask = (method, params) => invoke('ask', { device, request: { method, params } })
  return {
    device,
    actionItems: () => ask('action_items'),
    systemInfo: () => ask('system_info'),
    appInventory: () => ask('app_inventory'),
    appIcon: (path, size) => ask('app_icon', { path, size }),
    appDetail: (key) => ask('app_detail', { key }),
    diskUsage: () => ask('disk_usage'),
    diskKind: (name) => ask('disk_kind', { name }),
    openTabs: () => ask('open_tabs'),
    displays: () => ask('displays'),
    backupSets: () => ask('backup_sets'),
    updatesReport: () => ask('updates_report'),
    taskRows: () => ask('task_rows'),
    runTask: (name) => ask('run_task', { name }),
    runHistory: (name) => ask('run_history', { name }),
    resources: (period) => ask('resources', { period }),
    startRecording: (name) => ask('start_recording', { name }),
    stopRecording: () => ask('stop_recording'),
    cleanDisk: (kind, paths) => invoke('clean_disk', { device, kind, paths }),
    showLog: (name) => invoke('show_log', { device, name }),
    openAdvisory: (url) => invoke('open_advisory', { device, url }),
  }
}

export const thisMac = hostOf('')
