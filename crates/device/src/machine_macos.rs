use std::ffi::CString;
use std::process::Command;

use super::Machine;

pub fn read() -> Machine {
    Machine {
        system: "macOS".into(),
        version: text("kern.osproductversion"),
        build: text("kern.osversion"),
        kernel: None,
        model: marketing_name(),
        model_identifier: text("hw.model"),
        chip: text("machdep.cpu.brand_string"),
        memory: number("hw.memsize"),
        booted: booted(),
        hostname: hostname(),
    }
}

pub fn hostname() -> Option<String> {
    text("kern.hostname").map(|name| name.trim_end_matches(".local").to_string())
}

fn sysctl(name: &str) -> Option<Vec<u8>> {
    let name = CString::new(name).ok()?;
    let mut size = 0;
    // SAFETY: a null buffer asks sysctl only for the size of the value.
    let found = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if found != 0 || size == 0 {
        return None;
    }
    let mut value = vec![0u8; size];
    // SAFETY: the buffer holds the size sysctl reported.
    let read = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    value.truncate(size);
    (read == 0).then_some(value)
}

fn text(name: &str) -> Option<String> {
    let value = sysctl(name)?;
    let text = String::from_utf8_lossy(&value);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn number(name: &str) -> Option<u64> {
    Some(u64::from_ne_bytes(sysctl(name)?.get(..8)?.try_into().ok()?))
}

fn booted() -> Option<u64> {
    let value = sysctl("kern.boottime")?;
    i64::from_ne_bytes(value.get(..8)?.try_into().ok()?)
        .try_into()
        .ok()
}

fn marketing_name() -> Option<String> {
    let listing = super::output(Command::new("/usr/sbin/ioreg").args([
        "-p",
        "IODeviceTree",
        "-r",
        "-n",
        "product",
        "-d",
        "1",
    ]))?;
    let line = listing
        .lines()
        .find(|line| line.contains("\"product-name\""))?;
    let name = line.split_once("<\"")?.1.split_once("\">")?.0;
    Some(name.trim_end_matches('\0').to_string())
}
