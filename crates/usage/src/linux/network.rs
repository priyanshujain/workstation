use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use anyhow::{Result, bail, ensure};

use super::machine::physical_interfaces;
use super::number;
use super::processes::file;
use super::units::Membership;
use crate::snapshot::{Socket, Transfer};

const SOCK_DIAG_BY_FAMILY: u16 = 20;
const HEADER_BYTES: usize = 16;
const REQUEST_BYTES: usize = HEADER_BYTES + 56;
const MESSAGE_BYTES: usize = 72;
const WITH_TCP_INFO: u8 = 1 << 1;
const EVERY_STATE: u32 = u32::MAX;
const TCP_INFO: u16 = 2;
const CGROUP_ID: u16 = 21;
const ACKED_AT: usize = 120;
const RECEIVED_AT: usize = 128;
const LONGEST_ANSWER_SECONDS: i64 = 5;

struct Connection {
    cookie: u64,
    inode: u32,
    local: IpAddr,
    cgroup: u64,
    bytes: Transfer,
}

pub fn sockets(members: &BTreeMap<u32, Membership>) -> Result<BTreeMap<u64, Socket>> {
    let physical = physical_addresses()?;
    let mut connections = Vec::new();
    for family in [libc::AF_INET, libc::AF_INET6] {
        connections.extend(list(family as u8)?);
    }
    connections.retain(|connection| physical.contains(&connection.local));

    let cgroups: BTreeSet<u64> = connections.iter().map(|found| found.cgroup).collect();
    let mut inside: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
    for (pid, membership) in members {
        if cgroups.contains(&membership.cgroup) {
            inside.entry(membership.cgroup).or_default().push(*pid);
        }
    }
    let holders: BTreeMap<u32, u32> = inside
        .values()
        .filter(|pids| pids.len() > 1)
        .flatten()
        .flat_map(|&pid| held_sockets(pid).into_iter().map(move |inode| (inode, pid)))
        .collect();
    Ok(connections
        .into_iter()
        .filter_map(|connection| {
            let anyone = || inside.get(&connection.cgroup)?.first().copied();
            let pid = holders.get(&connection.inode).copied().or_else(anyone)?;
            let socket = Socket {
                pid,
                bytes: connection.bytes,
            };
            Some((connection.cookie, socket))
        })
        .collect())
}

fn held_sockets(pid: u32) -> Vec<u32> {
    std::fs::read_dir(file(pid, "fd"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|handle| {
            let target = std::fs::read_link(handle.path()).ok()?;
            let inode = target.to_str()?.strip_prefix("socket:[")?;
            number(inode.strip_suffix(']')?)?.try_into().ok()
        })
        .collect()
}

fn list(family: u8) -> Result<Vec<Connection>> {
    let socket = open()?;
    let mut request = [0u8; REQUEST_BYTES];
    request[0..4].copy_from_slice(&(REQUEST_BYTES as u32).to_ne_bytes());
    request[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    let flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
    request[6..8].copy_from_slice(&flags.to_ne_bytes());
    request[16] = family;
    request[17] = libc::IPPROTO_TCP as u8;
    request[18] = WITH_TCP_INFO;
    request[20..24].copy_from_slice(&EVERY_STATE.to_ne_bytes());
    // SAFETY: the buffer is valid for its whole length.
    let sent = unsafe {
        libc::send(
            socket.as_raw_fd(),
            request.as_ptr().cast(),
            request.len(),
            0,
        )
    };
    ensure!(
        sent == request.len() as isize,
        "cannot ask for the sockets: {}",
        std::io::Error::last_os_error()
    );

    let mut found = Vec::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        // SAFETY: the buffer is valid for its whole length.
        let length = unsafe {
            libc::recv(
                socket.as_raw_fd(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                0,
            )
        };
        ensure!(
            length > 0,
            "cannot list the sockets: {}",
            std::io::Error::last_os_error()
        );
        let mut rest = &buffer[..length as usize];
        while let Some((kind, message, after)) = next_message(rest) {
            match i32::from(kind) {
                libc::NLMSG_DONE => return Ok(found),
                libc::NLMSG_ERROR => bail!("the kernel refused to list the sockets"),
                _ => found.extend(connection(message)),
            }
            rest = after;
        }
    }
}

fn open() -> Result<OwnedFd> {
    // SAFETY: the new descriptor is owned by the returned value.
    let socket = unsafe {
        let descriptor = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_SOCK_DIAG,
        );
        ensure!(descriptor >= 0, std::io::Error::last_os_error());
        OwnedFd::from_raw_fd(descriptor)
    };
    // SAFETY: the structure is plain integers and lives during the call.
    let limited = unsafe {
        let mut limit: libc::timeval = std::mem::zeroed();
        limit.tv_sec = LONGEST_ANSWER_SECONDS as _;
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw const limit).cast(),
            size_of::<libc::timeval>() as u32,
        )
    };
    ensure!(limited == 0, std::io::Error::last_os_error());
    Ok(socket)
}

fn next_message(bytes: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    let length = u32_at(bytes, 0)? as usize;
    let kind = u16_at(bytes, 4)?;
    let message = bytes.get(HEADER_BYTES..length)?;
    Some((kind, message, bytes.get(aligned(length)..).unwrap_or(&[])))
}

fn connection(message: &[u8]) -> Option<Connection> {
    let source: [u8; 16] = message.get(8..24)?.try_into().ok()?;
    let local = if i32::from(*message.first()?) == libc::AF_INET {
        IpAddr::V4(Ipv4Addr::new(source[0], source[1], source[2], source[3]))
    } else {
        Ipv6Addr::from(source).to_canonical()
    };
    let (mut cgroup, mut bytes) = (None, None);
    let mut rest = message.get(MESSAGE_BYTES..)?;
    while let (Some(length), Some(kind)) = (u16_at(rest, 0), u16_at(rest, 2)) {
        let value = rest.get(4..length.into())?;
        match kind {
            CGROUP_ID => cgroup = u64_at(value, 0),
            TCP_INFO => {
                bytes = Some(Transfer {
                    received: u64_at(value, RECEIVED_AT)?,
                    sent: u64_at(value, ACKED_AT)?,
                });
            }
            _ => {}
        }
        rest = rest.get(aligned(length.into())..).unwrap_or(&[]);
    }
    Some(Connection {
        cookie: u64_at(message, 44)?,
        inode: u32_at(message, 68)?,
        local,
        cgroup: cgroup?,
        bytes: bytes?,
    })
}

fn physical_addresses() -> Result<BTreeSet<IpAddr>> {
    let physical: BTreeSet<String> = physical_interfaces().collect();
    let mut first = std::ptr::null_mut();
    // SAFETY: the list is freed below and every pointer is checked before use.
    unsafe {
        ensure!(
            libc::getifaddrs(&mut first) == 0,
            std::io::Error::last_os_error()
        );
        let mut found = BTreeSet::new();
        let mut next = first;
        while let Some(entry) = next.as_ref() {
            next = entry.ifa_next;
            let name = CStr::from_ptr(entry.ifa_name).to_string_lossy();
            let Some(address) = entry.ifa_addr.as_ref() else {
                continue;
            };
            if !physical.contains(name.as_ref()) {
                continue;
            }
            match i32::from(address.sa_family) {
                libc::AF_INET => {
                    let address = entry.ifa_addr.cast::<libc::sockaddr_in>().read_unaligned();
                    let address = Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr));
                    found.insert(IpAddr::V4(address));
                }
                libc::AF_INET6 => {
                    let address = entry.ifa_addr.cast::<libc::sockaddr_in6>().read_unaligned();
                    found.insert(IpAddr::V6(address.sin6_addr.s6_addr.into()));
                }
                _ => {}
            }
        }
        libc::freeifaddrs(first);
        ensure!(!found.is_empty(), "no physical interface has an address");
        Ok(found)
    }
}

fn aligned(length: usize) -> usize {
    length.next_multiple_of(4).max(4)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_ne_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn the_kernel_reports_the_bytes_of_a_real_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        client.write_all(&[7; 5000]).unwrap();
        server.read_exact(&mut [0; 5000]).unwrap();

        let found = list(libc::AF_INET as u8).unwrap();
        assert!(found.iter().any(|connection| {
            connection.local == IpAddr::V4(Ipv4Addr::LOCALHOST) && connection.bytes.received == 5000
        }));
    }
}
