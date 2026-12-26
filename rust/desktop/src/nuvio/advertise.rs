use super::lan::{self, Lan};
use std::{
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::oneshot;

const PREFIX: &str = "reelsignal-";
const SUFFIX: &str = ".local";

pub(super) fn new_hostname() -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("{PREFIX}{}{SUFFIX}", &id[..16])
}

pub(super) fn is_generated_hostname(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|name| name.strip_suffix(SUFFIX))
        .is_some_and(|label| {
            label.len() == 16
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

// The hostname is independent of the pairing token. Only an A record (or a
// minimal DNS-SD service with no private metadata) is advertised on the chosen
// physical LAN. The receiver still authenticates the token and peer address.
pub(super) struct Advertisement {
    // Closing this endpoint wakes the worker immediately, even on an idle LAN.
    #[cfg(target_os = "macos")]
    _shutdown: std::os::unix::net::UnixStream,
    #[cfg(not(target_os = "macos"))]
    _shutdown: oneshot::Sender<()>,
    healthy: Arc<AtomicBool>,
}

impl Advertisement {
    pub(super) async fn start(hostname: &str, address: Ipv4Addr, port: u16) -> Option<Self> {
        if !is_generated_hostname(hostname) {
            return None;
        }
        let lan = tauri::async_runtime::spawn_blocking(lan::interfaces)
            .await
            .ok()?
            .into_iter()
            .find(|lan| lan.address == address)?;
        #[cfg(target_os = "macos")]
        let (shutdown, closed) = std::os::unix::net::UnixStream::pair().ok()?;
        #[cfg(not(target_os = "macos"))]
        let (shutdown, closed) = oneshot::channel();
        let result = Self {
            _shutdown: shutdown,
            healthy: Arc::new(AtomicBool::new(false)),
        };
        let healthy = result.healthy.clone();
        let (ready, response) = oneshot::channel();
        let name = hostname.to_owned();
        std::thread::Builder::new()
            .name("reelsignal-mdns".into())
            .spawn(move || {
                platform::publish(name, lan, port, closed, healthy.clone(), ready);
                healthy.store(false, Ordering::Release);
            })
            .ok()?;
        if tokio::time::timeout(Duration::from_secs(4), response)
            .await
            .ok()?
            .is_ok()
            && result.healthy()
        {
            Some(result)
        } else {
            None
        }
    }

    pub(super) fn healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::*;
    use mdns_sd::{DaemonEvent, IfKind, ServiceDaemon, ServiceInfo};
    use std::collections::HashMap;

    pub(super) fn publish(
        hostname: String,
        lan: Lan,
        port: u16,
        mut closed: oneshot::Receiver<()>,
        healthy: Arc<AtomicBool>,
        ready: oneshot::Sender<()>,
    ) {
        let Ok(daemon) = ServiceDaemon::new() else {
            return;
        };
        let run = || -> Option<()> {
            daemon.disable_interface(IfKind::All).ok()?;
            daemon
                .enable_interface(IfKind::Addr(lan.address.into()))
                .ok()?;
            let monitor = daemon.monitor().ok()?;
            let instance = hostname.strip_suffix(SUFFIX)?;
            let info = ServiceInfo::new(
                "_reelsignal._tcp.local.",
                instance,
                &format!("{hostname}."),
                lan.address.to_string(),
                port,
                None::<HashMap<String, String>>,
            )
            .ok()?;
            let full = info.get_fullname().to_owned();
            daemon.register(info).ok()?;
            let mut ready = Some(ready);
            tauri::async_runtime::block_on(async {
                loop {
                    let event = tokio::select! {
                        biased;
                        _ = &mut closed => break,
                        event = monitor.recv_async() => event,
                    };
                    match event {
                        Ok(DaemonEvent::Announce(name, _)) if name == full => {
                            if let Some(sender) = ready.take() {
                                healthy.store(true, Ordering::Release);
                                if sender.send(()).is_err() {
                                    break;
                                }
                            }
                        }
                        // Do not silently rename an installed URL after a conflict.
                        Ok(DaemonEvent::NameChange(_)) | Ok(DaemonEvent::Error(_)) => break,
                        Ok(DaemonEvent::IpDel(ip)) if ip == std::net::IpAddr::V4(lan.address) => {
                            break;
                        }
                        Err(_) => break,
                        _ => {}
                    }
                }
            });
            let _ = daemon.unregister(&full);
            Some(())
        };
        let _ = run();
        healthy.store(false, Ordering::Release);
        let _ = daemon.shutdown();
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::{
        ffi::{CString, c_char, c_int, c_void},
        os::{fd::AsRawFd, unix::net::UnixStream},
        ptr,
    };

    pub(super) fn wait_for_event(service: c_int, closed: &UnixStream) -> bool {
        if service < 0 {
            return false;
        }
        let mut fds = [service, closed.as_raw_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        loop {
            // SAFETY: both descriptors are live for this call, and poll can
            // only write to the two entries in this worker's array.
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) } < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return false;
            }
            // Withdrawal wins if Bonjour and the close signal arrive together.
            return fds[1].revents == 0 && fds[0].revents == libc::POLLIN;
        }
    }

    type ServiceRef = *mut c_void;
    type RecordRef = *mut c_void;
    type RegisterReply = unsafe extern "C" fn(ServiceRef, RecordRef, u32, i32, *mut c_void);
    unsafe extern "C" {
        fn DNSServiceCreateConnection(service: *mut ServiceRef) -> i32;
        fn DNSServiceRegisterRecord(
            service: ServiceRef,
            record: *mut RecordRef,
            flags: u32,
            interface: u32,
            name: *const c_char,
            rrtype: u16,
            rrclass: u16,
            length: u16,
            data: *const c_void,
            ttl: u32,
            reply: RegisterReply,
            context: *mut c_void,
        ) -> i32;
        fn DNSServiceRefSockFD(service: ServiceRef) -> c_int;
        fn DNSServiceProcessResult(service: ServiceRef) -> i32;
        fn DNSServiceRefDeallocate(service: ServiceRef);
    }

    struct Connection(ServiceRef);
    impl Drop for Connection {
        fn drop(&mut self) {
            // Deallocating the connection withdraws all its registered records.
            unsafe { DNSServiceRefDeallocate(self.0) };
        }
    }

    unsafe extern "C" fn registered(
        _: ServiceRef,
        _: RecordRef,
        _: u32,
        error: i32,
        context: *mut c_void,
    ) {
        // DNSServiceProcessResult invokes this callback on the same worker.
        unsafe {
            *context.cast::<Option<i32>>() = Some(error);
        }
    }

    pub(super) fn publish(
        hostname: String,
        lan: Lan,
        _port: u16,
        closed: UnixStream,
        healthy: Arc<AtomicBool>,
        ready: oneshot::Sender<()>,
    ) {
        let Some(index) = lan.index.filter(|index| *index != 0) else {
            return;
        };
        let Ok(name) = CString::new(format!("{hostname}.")) else {
            return;
        };
        let mut raw = ptr::null_mut();
        // SAFETY: raw is writable and only used on this worker thread.
        if unsafe { DNSServiceCreateConnection(&mut raw) } != 0 || raw.is_null() {
            return;
        }
        let connection = Connection(raw);
        let mut record = ptr::null_mut();
        let mut reply: Option<i32> = None;
        let address = lan.address.octets();
        // Register a unique IPv4 address record with the native Bonjour daemon,
        // on the selected interface only. The callback context outlives the record.
        if unsafe {
            DNSServiceRegisterRecord(
                connection.0,
                &mut record,
                0x20,
                index,
                name.as_ptr(),
                1,
                1,
                4,
                address.as_ptr().cast(),
                120,
                registered,
                (&mut reply as *mut Option<i32>).cast(),
            )
        } != 0
        {
            return;
        }
        let mut ready = Some(ready);
        // SAFETY: the connection owns the descriptor, accessed on this worker.
        let service = unsafe { DNSServiceRefSockFD(connection.0) };
        while wait_for_event(service, &closed) {
            if unsafe { DNSServiceProcessResult(connection.0) } != 0 {
                break;
            }
            if let Some(error) = reply.take() {
                if error != 0 {
                    break;
                }
                if let Some(sender) = ready.take() {
                    healthy.store(true, Ordering::Release);
                    if sender.send(()).is_err() {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertisement_names_are_unique_and_scoped() {
        let a = new_hostname();
        assert!(is_generated_hostname(&a));
        assert_ne!(a, new_hostname());
        assert!(!is_generated_hostname("example.local"));
        assert!(!is_generated_hostname("reelsignal-123.local"));
        assert!(!is_generated_hostname(
            "reelsignal-1234567890abcdef.example.com"
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn idle_advertisement_wakes_on_service_data_or_withdrawal() {
        use std::{
            io::Write,
            os::{fd::AsRawFd, unix::net::UnixStream},
        };
        for withdraw in [false, true] {
            let (mut send, service) = UnixStream::pair().unwrap();
            let (shutdown, closed) = UnixStream::pair().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                tx.send(platform::wait_for_event(service.as_raw_fd(), &closed))
                    .unwrap();
            });
            if withdraw {
                drop(shutdown);
            } else {
                send.write_all(b"x").unwrap();
            }
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), !withdraw);
            worker.join().unwrap();
        }
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "requires an active Bonjour LAN"]
    async fn native_alias_registers_on_selected_lan() {
        let selected = lan::interfaces().into_iter().next().expect("eligible LAN");
        let name = new_hostname();
        let advertiser = Advertisement::start(&name, selected.address, 52000)
            .await
            .expect("Bonjour registered the alias");
        assert!(advertiser.healthy());
        assert!(
            lan::private_addresses(&name)
                .await
                .contains(&selected.address)
        );
        let health = advertiser.healthy.clone();
        drop(advertiser);
        tokio::time::timeout(Duration::from_secs(2), async {
            while health.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("old advertisement shut down");
        // A new process can advertise the same persisted hostname again.
        let relaunched = Advertisement::start(&name, selected.address, 52000)
            .await
            .expect("Bonjour registered the same alias after restart");
        assert!(relaunched.healthy());
        assert!(
            lan::private_addresses(&name)
                .await
                .contains(&selected.address)
        );
    }
}
