//! This PC's IPv4 addresses with the name of their interface (GLOSSARY G-80), as the OS gives them
//! (`Ethernet`, `Wi-Fi`, `eth0`, a VPN's own name). When the ACS listens on 0.0.0.0 a device may
//! reach it on any of them, and a desk PC often has more than one network (wired to the device,
//! Wi-Fi to the office): the screen lists them all and the server certificate names them all.
//! Read straight from the OS (Windows `GetAdaptersAddresses`, Unix `getifaddrs`), no packet sent.

use std::net::Ipv4Addr;

/// One IPv4 address of an interface that is up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    /// The interface's name as the OS shows it.
    pub name: String,
    pub addr: Ipv4Addr,
}

/// The IPv4 addresses of the interfaces that are up, loopback left out, in the OS's order.
pub fn ipv4_interfaces() -> Vec<Interface> {
    let mut list = os::list();
    list.retain(|i| !i.addr.is_loopback() && !i.addr.is_unspecified());
    list
}

#[cfg(windows)]
mod os {
    use std::net::Ipv4Addr;

    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    use super::Interface;

    pub fn list() -> Vec<Interface> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        // Microsoft's advice: start with 15 KB; the call says how much it needs if that is short.
        let mut size: u32 = 15 * 1024;
        for _ in 0..4 {
            // u64 words, so the list's structures are aligned.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            // SAFETY: `buf` holds at least `size` bytes, 8-byte aligned; the call writes no more.
            let rc = unsafe { GetAdaptersAddresses(u32::from(AF_INET), flags, std::ptr::null(), first, &mut size) };
            if rc == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if rc != 0 {
                return Vec::new();
            }
            let mut out = Vec::new();
            let mut adapter = first.cast_const();
            // SAFETY: the call built a linked list inside `buf`, which outlives this loop; every
            // pointer in it is null or points into `buf`.
            unsafe {
                while let Some(a) = adapter.as_ref() {
                    if a.OperStatus == IfOperStatusUp {
                        let name = wide(a.FriendlyName);
                        let mut unicast = a.FirstUnicastAddress.cast_const();
                        while let Some(u) = unicast.as_ref() {
                            let sa = u.Address.lpSockaddr.cast_const();
                            if let Some(s) = sa.as_ref()
                                && s.sa_family == AF_INET
                            {
                                let sin = &*sa.cast::<SOCKADDR_IN>();
                                let addr = Ipv4Addr::from(sin.sin_addr.S_un.S_addr.to_ne_bytes());
                                out.push(Interface { name: name.clone(), addr });
                            }
                            unicast = u.Next.cast_const();
                        }
                    }
                    adapter = a.Next.cast_const();
                }
            }
            return out;
        }
        Vec::new()
    }

    /// A NUL-terminated UTF-16 string.
    ///
    /// # Safety
    /// `p` is null or points to a NUL-terminated UTF-16 string.
    unsafe fn wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0;
        // SAFETY: the string ends with a NUL, so every read up to it is inside the string.
        unsafe {
            while *p.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
        }
    }
}

#[cfg(unix)]
mod os {
    use std::ffi::CStr;
    use std::net::Ipv4Addr;

    use super::Interface;

    pub fn list() -> Vec<Interface> {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: getifaddrs fills `head` with a list that freeifaddrs releases below.
        if unsafe { libc::getifaddrs(&mut head) } != 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut p = head.cast_const();
        // SAFETY: every node and its name and address stay valid until freeifaddrs.
        unsafe {
            while let Some(i) = p.as_ref() {
                let up = i.ifa_flags & libc::IFF_UP as libc::c_uint != 0;
                if up
                    && let Some(sa) = i.ifa_addr.as_ref()
                    && i32::from(sa.sa_family) == libc::AF_INET
                {
                    let sin = &*i.ifa_addr.cast::<libc::sockaddr_in>();
                    let addr = Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes());
                    let name = CStr::from_ptr(i.ifa_name).to_string_lossy().into_owned();
                    out.push(Interface { name, addr });
                }
                p = i.ifa_next.cast_const();
            }
            libc::freeifaddrs(head);
        }
        out
    }
}

#[cfg(not(any(windows, unix)))]
mod os {
    pub fn list() -> Vec<super::Interface> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The OS answers, and no loopback address is in the list (what the list holds depends on the
    /// PC, so only its shape is checked).
    #[test]
    fn the_list_has_no_loopback_and_every_entry_is_named() {
        for i in ipv4_interfaces() {
            assert!(!i.addr.is_loopback() && !i.addr.is_unspecified(), "{i:?}");
            assert!(!i.name.is_empty(), "{i:?}");
        }
    }
}
