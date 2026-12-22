use super::{Device, Lan, route_to};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    net::{IpAddr, Ipv4Addr},
    ptr,
    time::{Duration, Instant},
};

type ServiceRef = *mut c_void;
type BrowseReply = unsafe extern "C" fn(
    ServiceRef,
    u32,
    u32,
    i32,
    *const c_char,
    *const c_char,
    *const c_char,
    *mut c_void,
);
type ResolveReply = unsafe extern "C" fn(
    ServiceRef,
    u32,
    u32,
    i32,
    *const c_char,
    *const c_char,
    u16,
    u16,
    *const u8,
    *mut c_void,
);

unsafe extern "C" {
    fn DNSServiceBrowse(
        service: *mut ServiceRef,
        flags: u32,
        interface: u32,
        kind: *const c_char,
        domain: *const c_char,
        reply: BrowseReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceResolve(
        service: *mut ServiceRef,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        reply: ResolveReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefSockFD(service: ServiceRef) -> c_int;
    fn DNSServiceProcessResult(service: ServiceRef) -> i32;
    fn DNSServiceRefDeallocate(service: ServiceRef);
    fn TXTRecordGetValuePtr(
        size: u16,
        record: *const u8,
        key: *const c_char,
        value_size: *mut u8,
    ) -> *const u8;
}

struct Service(ServiceRef);

impl Service {
    fn process(&self, timeout: Duration) -> bool {
        // The DNS-SD reference owns the descriptor. Poll before processing so the
        // native daemon cannot block this worker indefinitely waiting for a reply.
        unsafe {
            let mut fd = libc::pollfd {
                fd: DNSServiceRefSockFD(self.0),
                events: libc::POLLIN,
                revents: 0,
            };
            libc::poll(&mut fd, 1, timeout.as_millis().max(1) as c_int) == 1
                && fd.revents & libc::POLLIN != 0
                && DNSServiceProcessResult(self.0) == 0
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        unsafe { DNSServiceRefDeallocate(self.0) };
    }
}

const ADD: u32 = 2;
const MAX_SERVICES: usize = 32;

unsafe extern "C" fn found(
    _: ServiceRef,
    flags: u32,
    _: u32,
    error: i32,
    name: *const c_char,
    _: *const c_char,
    _: *const c_char,
    context: *mut c_void,
) {
    if error != 0 || name.is_null() {
        return;
    }
    // DNSServiceProcessResult invokes this callback on the same worker. The
    // context remains live until the service reference is deallocated.
    let names = unsafe { &mut *context.cast::<Vec<CString>>() };
    let name = unsafe { CStr::from_ptr(name) };
    if flags & ADD != 0 && names.len() < MAX_SERVICES && !names.iter().any(|item| item == name) {
        names.push(name.to_owned());
    } else if flags & ADD == 0 {
        names.retain(|item| item != name);
    }
}

unsafe extern "C" fn resolved(
    _: ServiceRef,
    _: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    host: *const c_char,
    _: u16,
    length: u16,
    txt: *const u8,
    context: *mut c_void,
) {
    let result = unsafe { &mut *context.cast::<Option<Option<String>>>() };
    *result = Some(None);
    if error != 0 || host.is_null() || txt.is_null() {
        return;
    }
    let mut size = 0;
    let model = unsafe { TXTRecordGetValuePtr(length, txt, c"model".as_ptr(), &mut size) };
    if model.is_null()
        || !unsafe { std::slice::from_raw_parts(model, size.into()) }.starts_with(b"AppleTV")
    {
        return;
    }
    if let Ok(host) = unsafe { CStr::from_ptr(host) }.to_str()
        && host.to_ascii_lowercase().ends_with(".local.")
    {
        *result = Some(Some(host.to_owned()));
    }
}

fn browse(index: u32) -> Vec<CString> {
    let mut names = Vec::new();
    let mut service = ptr::null_mut();
    let error = unsafe {
        DNSServiceBrowse(
            &mut service,
            0,
            index,
            c"_airplay._tcp".as_ptr(),
            c"local.".as_ptr(),
            found,
            (&mut names as *mut Vec<CString>).cast(),
        )
    };
    if error == 0 && !service.is_null() {
        let service = Service(service);
        let deadline = Instant::now() + Duration::from_millis(950);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if !service.process(left) {
                break;
            }
        }
    }
    names
}

fn resolve(index: u32, name: &CStr) -> Option<String> {
    let mut host = None;
    let mut service = ptr::null_mut();
    let error = unsafe {
        DNSServiceResolve(
            &mut service,
            0,
            index,
            name.as_ptr(),
            c"_airplay._tcp".as_ptr(),
            c"local.".as_ptr(),
            resolved,
            (&mut host as *mut Option<Option<String>>).cast(),
        )
    };
    if error == 0 && !service.is_null() {
        let service = Service(service);
        service.process(Duration::from_millis(850));
    }
    host.flatten()
}

pub(super) async fn discover(interfaces: &[Lan]) -> Vec<Device> {
    let mut discovery = tokio::task::JoinSet::new();
    for lan in interfaces.iter().cloned() {
        let Some(index) = lan.index.filter(|index| *index != 0) else {
            continue;
        };
        discovery.spawn(async move {
            let names = tauri::async_runtime::spawn_blocking(move || browse(index))
                .await
                .unwrap_or_default();
            let mut lookups = tokio::task::JoinSet::new();
            for name in names {
                let lan = lan.clone();
                lookups.spawn(async move {
                    let name_copy = name.clone();
                    let host =
                        tauri::async_runtime::spawn_blocking(move || resolve(index, &name_copy))
                            .await
                            .ok()??;
                    let address = tokio::time::timeout(
                        Duration::from_secs(1),
                        tokio::net::lookup_host((host.as_str(), 0)),
                    )
                    .await
                    .ok()?
                    .ok()?
                    .find_map(|socket| match socket.ip() {
                        IpAddr::V4(address) if reachable(&lan, address) => Some(address),
                        _ => None,
                    })?;
                    Some(Device {
                        name: name.to_string_lossy().into_owned(),
                        kind: "Apple TV",
                        address,
                        interface: lan.address,
                        hostname: super::local_hostname(&host),
                    })
                });
            }
            let mut devices = Vec::new();
            while let Some(result) = lookups.join_next().await {
                if let Ok(Some(device)) = result {
                    devices.push(device);
                }
            }
            devices
        });
    }
    let mut devices = Vec::new();
    while let Some(result) = discovery.join_next().await {
        if let Ok(found) = result {
            devices.extend(found);
        }
    }
    devices.sort_by(|a, b| (&a.name, a.address).cmp(&(&b.name, b.address)));
    let mut addresses = std::collections::HashSet::new();
    devices.retain(|device| addresses.insert(device.address));
    devices
}

fn reachable(lan: &Lan, address: Ipv4Addr) -> bool {
    lan.reaches(address) && route_to(address) == Some(lan.address)
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires a physical LAN with a reachable Apple TV"]
async fn native_bonjour_reaches_an_apple_tv() {
    let interfaces = super::interfaces();
    let devices = discover(&interfaces).await;
    assert!(!interfaces.is_empty(), "no eligible LAN interface");
    assert!(
        !devices.is_empty(),
        "native Bonjour did not resolve a reachable Apple TV"
    );
}
