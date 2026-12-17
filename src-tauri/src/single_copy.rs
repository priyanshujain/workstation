use objc2_app_kit::NSRunningApplication;

pub fn keep_newest() {
    let this = NSRunningApplication::currentApplication();
    let Some(identifier) = this.bundleIdentifier() else {
        return;
    };
    let mut copies: Vec<_> =
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&identifier)
            .iter()
            .chain([this])
            .filter_map(|copy| started(copy.processIdentifier()))
            .collect();
    copies.sort_unstable();
    copies.dedup();
    copies.pop();
    for (_, _, pid) in copies {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

fn started(pid: libc::pid_t) -> Option<(u64, u64, libc::pid_t)> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let info = unsafe {
        let filled = libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        );
        (filled == size).then(|| info.assume_init())?
    };
    Some((info.pbi_start_tvsec, info.pbi_start_tvusec, pid))
}
