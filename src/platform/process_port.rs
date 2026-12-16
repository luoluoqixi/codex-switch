//! Cross-platform loopback TCP listener discovery and process ownership checks.
//!
//! Used before and after CDP HTTP/WebSocket connections so we never connect to
//! an arbitrary local service or a wildcard-bound debugging port.
use anyhow::Result;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use anyhow::{Context, bail, ensure};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::fs;
use std::path::Path;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListenerBind {
    LoopbackV4,
    LoopbackV6,
    WildcardV4,
    WildcardV6,
}

/// Enumerate TCP listeners bound to loopback or wildcard addresses on `port`
/// along with each owning process executable path (when readable).
pub(crate) fn port_listeners(port: u16) -> Result<Vec<(ListenerBind, Option<PathBuf>)>> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        platform::port_listeners(port)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = port;
        Ok(Vec::new())
    }
}

/// Enumerate local loopback (`127.0.0.1` / `::1` / `::ffff:127.0.0.1`) TCP
/// listener ports owned by processes matching `matcher`.
pub(crate) fn loopback_listener_ports(
    expected: Option<&Path>,
    fallback_matcher: impl Fn(&Path) -> bool,
) -> Result<Vec<u16>> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        platform::loopback_listener_ports(expected, fallback_matcher)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (expected, fallback_matcher);
        Ok(Vec::new())
    }
}

/// Verify that every socket listening on `port` is bound strictly to loopback
/// and has an owner belonging to `expected` (when known) or matching
/// `fallback_matcher`. On macOS, other processes may inherit the same socket.
/// An absent listener is allowed so callers can probe before the target starts.
pub(crate) fn verify_loopback_listener(
    port: u16,
    expected: Option<&Path>,
    fallback_matcher: impl Fn(&Path) -> bool,
) -> Result<()> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        platform::verify_loopback_listener(port, expected, fallback_matcher)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (port, expected, fallback_matcher);
        Ok(())
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn same_executable(actual: &Path, expected: &Path) -> Result<bool> {
    let actual = fs::canonicalize(actual).context(crate::tr!(
        "identity.could_not_verify_the_debugging_process_s_actual_path"
    ))?;
    let expected = fs::canonicalize(expected).context(crate::tr!(
        "identity.could_not_verify_the_selected_app_s_actual_path"
    ))?;
    #[cfg(target_os = "windows")]
    {
        Ok(actual
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy()))
    }
    #[cfg(target_os = "macos")]
    {
        if actual == expected {
            return Ok(true);
        }
        // On macOS, callers often identify the `.app` bundle while the listening
        // process executable lives under `<bundle>/Contents/...`.
        Ok(expected.extension().is_some_and(|ext| ext == "app")
            && actual.starts_with(expected.join("Contents")))
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use std::{
        collections::HashMap,
        ffi::OsString,
        mem::{offset_of, size_of},
        os::windows::ffi::OsStringExt,
    };
    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE},
            NetworkManagement::IpHelper::{
                GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
                MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
            },
            Networking::WinSock::{AF_INET, AF_INET6},
            System::Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        core::PWSTR,
    };

    const IPV6_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    const IPV4_MAPPED_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 127, 0, 0, 1];

    pub(super) fn port_listeners(port: u16) -> Result<Vec<(ListenerBind, Option<PathBuf>)>> {
        let mut raw = Vec::new();
        let table = tcp_table(AF_INET.0.into())?;
        for row in
            table_rows::<MIB_TCPROW_OWNER_PID>(&table, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
        {
            if u16::from_be(row.dwLocalPort as u16) != port {
                continue;
            }
            let bind = match row.dwLocalAddr.to_ne_bytes() {
                [127, 0, 0, 1] => ListenerBind::LoopbackV4,
                [0, 0, 0, 0] => ListenerBind::WildcardV4,
                _ => continue,
            };
            raw.push((bind, row.dwOwningPid));
        }
        let table = tcp_table(AF_INET6.0.into())?;
        for row in
            table_rows::<MIB_TCP6ROW_OWNER_PID>(&table, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
        {
            if u16::from_be(row.dwLocalPort as u16) != port {
                continue;
            }
            let bind = if row.ucLocalAddr == IPV4_MAPPED_LOOPBACK {
                ListenerBind::LoopbackV4
            } else if row.ucLocalAddr == IPV6_LOOPBACK {
                ListenerBind::LoopbackV6
            } else if row.ucLocalAddr == [0; 16] {
                ListenerBind::WildcardV6
            } else {
                continue;
            };
            raw.push((bind, row.dwOwningPid));
        }
        let mut cache = HashMap::new();
        Ok(raw
            .into_iter()
            .map(|(bind, pid)| {
                let exe = cache
                    .entry(pid)
                    .or_insert_with(|| executable(pid).ok())
                    .clone();
                (bind, exe)
            })
            .collect())
    }

    pub(super) fn loopback_listener_ports(
        expected: Option<&Path>,
        fallback_matcher: impl Fn(&Path) -> bool,
    ) -> Result<Vec<u16>> {
        let mut listeners = Vec::new();
        let table = tcp_table(AF_INET.0.into())?;
        for row in
            table_rows::<MIB_TCPROW_OWNER_PID>(&table, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
        {
            if row.dwLocalAddr.to_ne_bytes() == [127, 0, 0, 1] {
                listeners.push((u16::from_be(row.dwLocalPort as u16), row.dwOwningPid));
            }
        }
        let table = tcp_table(AF_INET6.0.into())?;
        for row in
            table_rows::<MIB_TCP6ROW_OWNER_PID>(&table, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
        {
            if row.ucLocalAddr == IPV4_MAPPED_LOOPBACK || row.ucLocalAddr == IPV6_LOOPBACK {
                listeners.push((u16::from_be(row.dwLocalPort as u16), row.dwOwningPid));
            }
        }
        let mut owners = HashMap::new();
        let mut ports = Vec::new();
        for (port, pid) in listeners {
            let trusted = owners.entry(pid).or_insert_with(|| {
                executable(pid).is_ok_and(|actual| match expected {
                    Some(expected) => same_executable(&actual, expected).unwrap_or(false),
                    None => fallback_matcher(&actual),
                })
            });
            if *trusted {
                ports.push(port);
            }
        }
        ports.sort_unstable();
        ports.dedup();
        Ok(ports)
    }

    pub(super) fn verify_loopback_listener(
        port: u16,
        expected: Option<&Path>,
        fallback_matcher: impl Fn(&Path) -> bool,
    ) -> Result<()> {
        let mut owners = Vec::new();
        let table = tcp_table(AF_INET.0.into())?;
        for row in
            table_rows::<MIB_TCPROW_OWNER_PID>(&table, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
        {
            if u16::from_be(row.dwLocalPort as u16) != port {
                continue;
            }
            let address = row.dwLocalAddr.to_ne_bytes();
            if address == [0, 0, 0, 0] {
                bail!(
                    crate::tr!("identity.theme_debugging_port_is_bound_to_all_network_interfaces"; port = port)
                );
            }
            if address == [127, 0, 0, 1] {
                owners.push(row.dwOwningPid);
            }
        }
        // An IPv6 wildcard listener may also accept IPv4 connections. Do not let
        // dual-stack sockets evade the ownership boundary.
        let table = tcp_table(AF_INET6.0.into())?;
        for row in
            table_rows::<MIB_TCP6ROW_OWNER_PID>(&table, offset_of!(MIB_TCP6TABLE_OWNER_PID, table))?
        {
            if u16::from_be(row.dwLocalPort as u16) != port {
                continue;
            }
            if row.ucLocalAddr == [0; 16] {
                bail!(
                    crate::tr!("identity.theme_debugging_port_is_bound_to_all_ipv6_network"; port = port)
                );
            }
            if row.ucLocalAddr == IPV4_MAPPED_LOOPBACK || row.ucLocalAddr == IPV6_LOOPBACK {
                owners.push(row.dwOwningPid);
            }
        }
        owners.sort_unstable();
        owners.dedup();
        for owner in owners {
            let actual = executable(owner).with_context(|| {
                crate::tr!("identity.could_not_verify_the_process_using_theme_debugging_port"; port = port)
            })?;
            if let Some(expected) = expected {
                ensure!(
                    same_executable(&actual, expected)?,
                    crate::tr!("identity.theme_debugging_port_is_in_use_by_another_app"; port = port)
                );
            } else {
                ensure!(
                    fallback_matcher(&actual),
                    crate::tr!("identity.theme_debugging_port_does_not_belong_to_a_recognized"; port = port)
                );
            }
        }
        Ok(())
    }

    fn tcp_table(family: u32) -> Result<Vec<u8>> {
        let mut size = 0;
        let initial = unsafe {
            GetExtendedTcpTable(
                None,
                &mut size,
                false,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        ensure!(
            initial == 0 || initial == 122,
            crate::tr!("identity.could_not_query_system_tcp_listeners"; arg0 = std::io::Error::from_raw_os_error(initial as i32))
        );
        for _ in 0..4 {
            let mut bytes = vec![0u8; size.max(4) as usize];
            let result = unsafe {
                GetExtendedTcpTable(
                    Some(bytes.as_mut_ptr().cast()),
                    &mut size,
                    false,
                    family,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            if result == 122 {
                continue;
            }
            ensure!(
                result == 0,
                crate::tr!("identity.could_not_read_system_tcp_listeners"; arg0 = std::io::Error::from_raw_os_error(result as i32))
            );
            ensure!(
                size as usize <= bytes.len(),
                crate::tr!("identity.invalid_system_tcp_listener_table_length")
            );
            bytes.truncate(size as usize);
            return Ok(bytes);
        }
        bail!(crate::tr!(
            "identity.the_system_tcp_listener_table_changed_too_quickly_try"
        ))
    }

    fn table_rows<T: Copy>(bytes: &[u8], offset: usize) -> Result<Vec<T>> {
        let count = u32::from_ne_bytes(
            bytes
                .get(..4)
                .context(crate::tr!(
                    "identity.invalid_system_tcp_listener_table_header"
                ))?
                .try_into()
                .unwrap(),
        ) as usize;
        let end = count
            .checked_mul(size_of::<T>())
            .and_then(|n| n.checked_add(offset))
            .context(crate::tr!(
                "identity.system_tcp_listener_table_length_overflow"
            ))?;
        ensure!(
            end <= bytes.len(),
            crate::tr!("identity.incomplete_system_tcp_listener_table")
        );
        Ok((0..count)
            .map(|index| unsafe {
                bytes
                    .as_ptr()
                    .add(offset + index * size_of::<T>())
                    .cast::<T>()
                    .read_unaligned()
            })
            .collect())
    }

    struct ProcessHandle(HANDLE);
    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    fn executable(pid: u32) -> Result<PathBuf> {
        let handle = ProcessHandle(
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.context(
                crate::tr!("identity.could_not_read_the_process_using_the_port"),
            )?,
        );
        let mut buffer = vec![0u16; 32768];
        let mut length = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        }
        .context(crate::tr!(
            "identity.could_not_read_the_app_path_for_the_port"
        ))?;
        Ok(PathBuf::from(OsString::from_wide(
            &buffer[..length as usize],
        )))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use crate::platform::system_command::output;
    use std::{
        collections::{HashMap, HashSet},
        process::Command,
    };

    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    pub(super) enum BindKind {
        LoopbackV4,
        LoopbackV6,
        WildcardV4,
        WildcardV6,
        Other,
    }

    struct Listener {
        pid: u32,
        bind: BindKind,
        port: u16,
        socket: Option<u64>,
    }

    pub(super) fn port_listeners(port: u16) -> Result<Vec<(ListenerBind, Option<PathBuf>)>> {
        let mut cache = HashMap::new();
        let mut result = Vec::new();
        for listener in list_listeners(Some(port))? {
            if listener.port != port {
                continue;
            }
            let mapped = match listener.bind {
                BindKind::LoopbackV4 => ListenerBind::LoopbackV4,
                BindKind::LoopbackV6 => ListenerBind::LoopbackV6,
                BindKind::WildcardV4 => ListenerBind::WildcardV4,
                BindKind::WildcardV6 => ListenerBind::WildcardV6,
                BindKind::Other => continue,
            };
            let exe = cache
                .entry(listener.pid)
                .or_insert_with(|| executable(listener.pid).ok())
                .clone();
            result.push((mapped, exe));
        }
        Ok(result)
    }

    pub(super) fn loopback_listener_ports(
        expected: Option<&Path>,
        fallback_matcher: impl Fn(&Path) -> bool,
    ) -> Result<Vec<u16>> {
        let listeners = list_listeners(None)?;
        let mut owners = HashMap::new();
        let mut ports = Vec::new();
        for listener in listeners {
            if !matches!(listener.bind, BindKind::LoopbackV4 | BindKind::LoopbackV6) {
                continue;
            }
            let trusted = owners.entry(listener.pid).or_insert_with(|| {
                executable(listener.pid).is_ok_and(|actual| match expected {
                    Some(expected) => same_executable(&actual, expected).unwrap_or(false),
                    None => fallback_matcher(&actual),
                })
            });
            if *trusted {
                ports.push(listener.port);
            }
        }
        ports.sort_unstable();
        ports.dedup();
        Ok(ports)
    }

    pub(super) fn verify_loopback_listener(
        port: u16,
        expected: Option<&Path>,
        fallback_matcher: impl Fn(&Path) -> bool,
    ) -> Result<()> {
        let mut trusted_sockets = HashSet::new();
        let mut failures = Vec::new();
        for listener in list_listeners(Some(port))? {
            if listener.port != port {
                continue;
            }
            match listener.bind {
                BindKind::WildcardV4 => bail!(
                    crate::tr!("identity.theme_debugging_port_is_bound_to_all_network_interfaces"; port = port)
                ),
                BindKind::WildcardV6 => bail!(
                    crate::tr!("identity.theme_debugging_port_is_bound_to_all_ipv6_network"; port = port)
                ),
                BindKind::LoopbackV4 | BindKind::LoopbackV6 => {}
                BindKind::Other => continue,
            }
            let verified = executable(listener.pid)
                .with_context(|| {
                    crate::tr!("identity.could_not_verify_the_process_using_theme_debugging_port"; port = port)
                })
                .and_then(|actual| {
                    if let Some(expected) = expected {
                        ensure!(
                            same_executable(&actual, expected)?,
                            crate::tr!("identity.theme_debugging_port_is_in_use_by_another_app"; port = port)
                        );
                    } else {
                        ensure!(
                            fallback_matcher(&actual),
                            crate::tr!("identity.theme_debugging_port_does_not_belong_to_a_recognized"; port = port)
                        );
                    }
                    Ok(())
                });
            match verified {
                Ok(()) => {
                    if let Some(socket) = listener.socket {
                        trusted_sockets.insert((listener.bind, listener.port, socket));
                    }
                }
                Err(error) => failures.push((listener, error)),
            }
        }
        // macOS reports an inherited listening descriptor for each holder. A
        // helper outside the app bundle can hold the very same socket as the
        // verified app. Only share trust for that socket, never the whole port.
        for (listener, error) in failures {
            if !listener.socket.is_some_and(|socket| {
                trusted_sockets.contains(&(listener.bind, listener.port, socket))
            }) {
                return Err(error);
            }
        }
        Ok(())
    }

    fn list_listeners(port: Option<u16>) -> Result<Vec<Listener>> {
        let mut command = Command::new("/usr/sbin/lsof");
        command.args(["-nP", "-a", "-sTCP:LISTEN", "-Fpfdn"]);
        match port {
            Some(port) => {
                command.arg(format!("-iTCP:{port}"));
            }
            None => {
                command.arg("-iTCP");
            }
        }
        let raw = match command.output() {
            Ok(out) => {
                // lsof exits 1 when no matching sockets exist; treat empty stdout as no listeners.
                if !out.status.success() && out.stdout.is_empty() {
                    return Ok(Vec::new());
                }
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    bail!(
                        crate::tr!("identity.could_not_query_system_tcp_listeners"; arg0 = stderr)
                    );
                }
                out.stdout
            }
            Err(error) => {
                bail!(crate::tr!("identity.could_not_query_system_tcp_listeners"; arg0 = error));
            }
        };
        Ok(parse_lsof_listeners(&String::from_utf8_lossy(&raw)))
    }

    fn executable(pid: u32) -> Result<PathBuf> {
        let mut command = Command::new("/bin/ps");
        command.args(["-ww", "-p", &pid.to_string(), "-o", "comm="]);
        let bytes = output(command).context(crate::tr!(
            "identity.could_not_read_the_app_path_for_the_port"
        ))?;
        let text = String::from_utf8_lossy(&bytes).trim().to_string();
        ensure!(
            !text.is_empty(),
            crate::tr!("identity.could_not_read_the_app_path_for_the_port")
        );
        Ok(PathBuf::from(text))
    }

    fn parse_lsof_listeners(text: &str) -> Vec<Listener> {
        let mut results = Vec::new();
        let mut current_pid = None;
        let mut current_socket = None;
        for line in text.lines() {
            if let Some(pid) = line.strip_prefix('p') {
                current_pid = pid.trim().parse::<u32>().ok();
                current_socket = None;
            } else if line.starts_with('f') {
                current_socket = None;
            } else if let Some(device) = line.strip_prefix('d') {
                // For macOS TCP sockets, lsof's device field identifies the
                // kernel socket and stays identical across inherited FDs.
                current_socket = device
                    .trim()
                    .strip_prefix("0x")
                    .and_then(|hex| u64::from_str_radix(hex, 16).ok())
                    .filter(|socket| *socket != 0);
            } else if let Some(name) = line.strip_prefix('n')
                && let Some(pid) = current_pid
                && let Some((bind, port)) = parse_lsof_endpoint(name.trim())
            {
                results.push(Listener {
                    pid,
                    bind,
                    port,
                    socket: current_socket,
                });
            }
        }
        results
    }

    fn parse_lsof_endpoint(endpoint: &str) -> Option<(BindKind, u16)> {
        let (host, port_str) = endpoint.rsplit_once(':')?;
        let port = port_str.parse::<u16>().ok()?;
        let bind = match host {
            "127.0.0.1" | "[::ffff:127.0.0.1]" => BindKind::LoopbackV4,
            "[::1]" => BindKind::LoopbackV6,
            "*" | "0.0.0.0" => BindKind::WildcardV4,
            "[::]" => BindKind::WildcardV6,
            _ => BindKind::Other,
        };
        Some((bind, port))
    }
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn loopback_listener_checks_verify_owner_and_reject_wildcards() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let wildcard = TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let wildcard_port = wildcard.local_addr().unwrap().port();
        let current = std::env::current_exe().unwrap();

        assert!(verify_loopback_listener(port, None, |_| false).is_err());
        verify_loopback_listener(port, Some(&current), |_| false).unwrap();
        assert!(verify_loopback_listener(wildcard_port, Some(&current), |_| false).is_err());

        let ports = loopback_listener_ports(Some(&current), |_| false).unwrap();
        assert!(ports.contains(&port));
        assert!(!ports.contains(&wildcard_port));
        assert!(
            !loopback_listener_ports(None, |_| false)
                .unwrap()
                .contains(&port)
        );

        let local_owners = port_listeners(port).unwrap();
        assert!(local_owners.iter().any(|(bind, exe)| {
            *bind == ListenerBind::LoopbackV4
                && exe
                    .as_deref()
                    .is_some_and(|path| same_executable(path, &current).unwrap_or(false))
        }));
        let wildcard_owners = port_listeners(wildcard_port).unwrap();
        assert!(
            wildcard_owners
                .iter()
                .any(|(bind, _)| *bind == ListenerBind::WildcardV4)
        );
    }
}
