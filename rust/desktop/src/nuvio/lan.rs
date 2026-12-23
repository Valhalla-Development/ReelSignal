use if_addrs::{IfAddr, get_if_addrs};
#[cfg(not(target_os = "macos"))]
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};
use serde::Serialize;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, UdpSocket},
    time::Duration,
};

#[cfg(target_os = "macos")]
#[path = "lan_macos.rs"]
mod macos;
#[cfg(target_os = "macos")]
use macos::discover;

#[cfg(not(target_os = "macos"))]
const AIRPLAY: &str = "_airplay._tcp.local.";

#[derive(Clone, Serialize)]
pub struct Lan {
    name: String,
    pub address: Ipv4Addr,
    #[serde(skip)]
    mask: Ipv4Addr,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    index: Option<u32>,
}

impl Lan {
    fn reaches(&self, device: Ipv4Addr) -> bool {
        same_subnet(self.address, self.mask, device)
    }
}

fn same_subnet(local: Ipv4Addr, mask: Ipv4Addr, peer: Ipv4Addr) -> bool {
    let mask = u32::from(mask);
    let network = u32::from(local) & mask;
    local.is_private()
        && peer.is_private()
        && peer != local
        && mask != 0
        && mask.trailing_zeros() == mask.count_zeros()
        && u32::from(peer) != network
        && u32::from(peer) != (network | !mask)
        && (u32::from(peer) & mask == network)
}

#[derive(Serialize)]
pub struct Device {
    name: String,
    kind: &'static str,
    address: Ipv4Addr,
    interface: Ipv4Addr,
    #[serde(skip_serializing_if = "Option::is_none")]
    hostname: Option<String>,
}

#[derive(Serialize)]
struct HostHint {
    hostname: String,
    address: Ipv4Addr,
}

#[derive(Serialize)]
pub struct NetworkSetup {
    interfaces: Vec<Lan>,
    devices: Vec<Device>,
    host_hint: Option<HostHint>,
}

#[tauri::command]
pub async fn nuvio_network() -> NetworkSetup {
    let interfaces = tauri::async_runtime::spawn_blocking(interfaces)
        .await
        .unwrap_or_default();
    let (devices, host_hint) = tokio::join!(discover(&interfaces), verified_host_hint(&interfaces));
    NetworkSetup {
        interfaces,
        devices,
        host_hint,
    }
}

#[cfg(not(windows))]
fn computer_hostname() -> Option<String> {
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "LocalHostName"])
        .output()
        .ok()?;
    #[cfg(not(target_os = "macos"))]
    let output = std::process::Command::new("hostname").output().ok()?;
    if !output.status.success() {
        return None;
    }
    hostname_hint(&String::from_utf8(output.stdout).ok()?)
}

#[cfg(windows)]
fn computer_hostname() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNamePhysicalDnsHostname, GetComputerNameExW,
    };

    // Read the local DNS label directly. Running hostname.exe from the tray
    // application creates a visible console on Windows.
    let mut name = [0u16; 256];
    let mut length = name.len() as u32;
    // SAFETY: name is writable for length UTF-16 elements and length is an in/out size.
    let ok = unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            name.as_mut_ptr(),
            &mut length,
        )
    };
    if ok == 0 {
        return None;
    }
    let name = String::from_utf16(name.get(..length as usize)?).ok()?;
    hostname_hint(&name)
}

fn hostname_hint(name: &str) -> Option<String> {
    let short = name.trim().split('.').next()?;
    local_hostname(&format!("{short}.local"))
}

async fn verified_host_hint(interfaces: &[Lan]) -> Option<HostHint> {
    let hostname = tauri::async_runtime::spawn_blocking(computer_hostname)
        .await
        .ok()??;
    let mut addresses: Vec<_> = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::lookup_host((format!("{hostname}."), 0)),
    )
    .await
    .ok()?
    .ok()?
    .filter_map(|socket| match socket.ip() {
        IpAddr::V4(ip) if ip.is_private() => Some(ip),
        _ => None,
    })
    .collect();
    addresses.sort();
    addresses.dedup();
    let [address] = addresses.as_slice() else {
        return None;
    };
    if !interfaces
        .iter()
        .any(|interface| interface.address == *address)
    {
        return None;
    }
    Some(HostHint {
        hostname,
        address: *address,
    })
}

fn interfaces() -> Vec<Lan> {
    let physical = physical_interfaces();
    let mut interfaces: Vec<_> = get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|interface| interface.is_oper_up() && !interface.is_p2p())
        .filter_map(|interface| {
            let IfAddr::V4(address) = interface.addr else {
                return None;
            };
            let name = physical.get(&interface.name)?.clone();
            address.ip.is_private().then_some(Lan {
                name,
                address: address.ip,
                mask: address.netmask,
                #[cfg(target_os = "macos")]
                index: interface.index,
            })
        })
        .collect();
    let default_route = route_to(Ipv4Addr::new(192, 0, 2, 1));
    interfaces.sort_by(|a, b| {
        (Some(a.address) != default_route, &a.name, a.address).cmp(&(
            Some(b.address) != default_route,
            &b.name,
            b.address,
        ))
    });
    interfaces
}

pub(super) fn local_hostname(input: &str) -> Option<String> {
    let name = input.trim().trim_end_matches('.').to_ascii_lowercase();
    if name.len() > 253
        || !name.ends_with(".local")
        || !name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return None;
    }
    Some(name)
}

pub(super) async fn resolve_private(input: &str, local: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    let input = input.trim();
    let addresses = if let Ok(ip) = input.parse::<Ipv4Addr>() {
        vec![ip]
    } else {
        let name = local_hostname(input)?;
        tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::lookup_host((format!("{name}."), 0)),
        )
        .await
        .ok()?
        .ok()?
        .filter_map(|address| match address.ip() {
            IpAddr::V4(ip) => Some(ip),
            _ => None,
        })
        .collect()
    };
    addresses.into_iter().find(|address| {
        address.is_private() && local.is_none_or(|local| valid_route(local, *address))
    })
}

pub(super) fn valid_route(local: Ipv4Addr, peer: Ipv4Addr) -> bool {
    get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .any(|interface| {
            interface.is_oper_up()
                && !interface.is_p2p()
                && matches!(interface.addr, IfAddr::V4(address)
                if address.ip == local && same_subnet(address.ip, address.netmask, peer))
        })
}

fn route_to(remote: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // UDP connect chooses a route without sending a packet.
    socket.connect((remote, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(address) => Some(address),
        IpAddr::V6(_) => None,
    }
}

#[cfg(not(target_os = "macos"))]
async fn discover(interfaces: &[Lan]) -> Vec<Device> {
    if interfaces.is_empty() {
        return Vec::new();
    }
    let Ok(daemon) = ServiceDaemon::new() else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    if daemon.disable_interface(IfKind::All).is_ok()
        && daemon
            .enable_interface(
                interfaces
                    .iter()
                    .map(|lan| IfKind::Addr(lan.address.into()))
                    .collect::<Vec<_>>(),
            )
            .is_ok()
        && let Ok(events) = daemon.browse(AIRPLAY)
    {
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while let Ok(event) = events.recv_async().await {
                let ServiceEvent::ServiceResolved(service) = event else {
                    continue;
                };
                let model = service.get_property_val_str("model").unwrap_or_default();
                if !model.starts_with("AppleTV") {
                    continue;
                }
                let name = service
                    .get_fullname()
                    .strip_suffix(AIRPLAY)
                    .unwrap_or(service.get_fullname())
                    .trim_end_matches('.');
                for address in service.get_addresses_v4() {
                    let selected = route_to(address);
                    let Some(lan) = interfaces
                        .iter()
                        .find(|lan| Some(lan.address) == selected && lan.reaches(address))
                    else {
                        continue;
                    };
                    if devices
                        .iter()
                        .any(|device: &Device| device.address == address)
                    {
                        continue;
                    }
                    devices.push(Device {
                        name: name.to_owned(),
                        kind: "Apple TV",
                        address,
                        interface: lan.address,
                        hostname: (service.get_addresses_v4().len() == 1)
                            .then(|| local_hostname(service.get_hostname()))
                            .flatten(),
                    });
                }
            }
        })
        .await;
    }
    let _ = daemon.shutdown();
    devices.sort_by(|a, b| (&a.name, a.address).cmp(&(&b.name, b.address)));
    devices
}

#[cfg(target_os = "macos")]
fn physical_interfaces() -> HashMap<String, String> {
    let output = std::process::Command::new("/usr/sbin/networksetup")
        .arg("-listallhardwareports")
        .output();
    output
        .ok()
        .filter(|output| output.status.success())
        .map(|output| hardware_ports(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

#[cfg(any(test, target_os = "macos"))]
fn hardware_ports(output: &str) -> HashMap<String, String> {
    output
        .split("\n\n")
        .filter_map(|entry| {
            let name = entry
                .lines()
                .find_map(|line| line.strip_prefix("Hardware Port: "))?;
            let device = entry
                .lines()
                .find_map(|line| line.strip_prefix("Device: "))?;
            let wired = name.to_ascii_lowercase().contains("ethernet");
            (physical_name(device) && (matches!(name, "Wi-Fi" | "AirPort") || wired))
                .then(|| (device.to_owned(), name.to_owned()))
        })
        .collect()
}

fn physical_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ![
        "bridge",
        "utun",
        "tun",
        "tap",
        "vnic",
        "veth",
        "virbr",
        "docker",
        "vmnet",
        "vethernet",
        "parallels",
        "tailscale",
        "wireguard",
        "vpn",
        "loopback",
    ]
    .iter()
    .any(|virtual_name| name.contains(virtual_name))
        && name != "lo"
}

#[cfg(target_os = "linux")]
fn physical_interfaces() -> HashMap<String, String> {
    get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| {
            let name = interface.name;
            let path = std::path::Path::new("/sys/class/net").join(&name);
            (physical_name(&name)
                && path.join("device").exists()
                && std::fs::read_to_string(path.join("type")).is_ok_and(|kind| kind.trim() == "1"))
            .then(|| (name.clone(), name))
        })
        .collect()
}

#[cfg(windows)]
fn physical_interfaces() -> HashMap<String, String> {
    use windows_sys::Win32::NetworkManagement::{
        IpHelper::{GetIfEntry2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, MIB_IF_ROW2},
        Ndis::IfOperStatusUp,
    };

    get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|interface| matches!(interface.addr, IfAddr::V4(_)))
        .filter_map(|interface| {
            let mut row = MIB_IF_ROW2 {
                InterfaceIndex: interface.index?,
                ..Default::default()
            };
            // SAFETY: row is initialized, writable and identifies a local interface
            // by the IPv4 interface index returned by GetAdaptersAddresses.
            if unsafe { GetIfEntry2(&mut row) } != 0 {
                return None;
            }
            let description = String::from_utf16_lossy(
                &row.Description[..row
                    .Description
                    .iter()
                    .position(|&ch| ch == 0)
                    .unwrap_or(row.Description.len())],
            );
            // HardwareInterface is the first bit in InterfaceAndOperStatusFlags.
            let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            let up = row.OperStatus == IfOperStatusUp;
            let lan = matches!(row.Type, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211);
            windows_port(&interface.name, &description, hardware, up, lan)
                .then(|| (interface.name.clone(), interface.name))
        })
        .collect()
}

#[cfg(any(test, windows))]
fn windows_port(name: &str, description: &str, hardware: bool, up: bool, lan: bool) -> bool {
    // Parallels presents the guest's VirtIO Ethernet adapter as hardware.
    // Still require Windows to report an active LAN interface and exclude
    // host-side virtual adapters, tunnels and VPNs by their names.
    let guest_ethernet = description.eq_ignore_ascii_case("Parallels VirtIO Ethernet Adapter");
    hardware && up && lan && physical_name(name) && (physical_name(description) || guest_ethernet)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_vpn_virtual_and_loopback_interfaces() {
        let mac = hardware_ports(
            "Hardware Port: Wi-Fi\nDevice: en0\n\nHardware Port: Parallels Ethernet\nDevice: vnic0\n\nHardware Port: Thunderbolt Bridge\nDevice: bridge0\n\nHardware Port: VPN Ethernet\nDevice: utun1",
        );
        assert_eq!(mac.keys().collect::<Vec<_>>(), ["en0"]);
        assert!(windows_port("Wi-Fi", "Intel Wi-Fi", true, true, true));
        assert!(windows_port("Ethernet", "Realtek PCIe", true, true, true));
        assert!(windows_port(
            "Ethernet",
            "Parallels VirtIO Ethernet Adapter",
            true,
            true,
            true
        ));
        assert!(!windows_port(
            "Ethernet",
            "Parallels VirtIO Ethernet Adapter",
            false,
            true,
            true
        ));
        assert!(!windows_port(
            "Ethernet",
            "Parallels Host-Only Ethernet Adapter",
            true,
            true,
            true
        ));
        assert!(!windows_port(
            "Ethernet",
            "Tailscale Tunnel",
            true,
            true,
            true
        ));
        assert!(!windows_port("vEthernet", "Hyper-V", true, true, true));
        assert!(!windows_port(
            "Ethernet",
            "Virtual adapter",
            false,
            true,
            true
        ));
        assert!(!windows_port("Ethernet", "Realtek PCIe", true, false, true));
        assert!(!windows_port("WAN", "WAN adapter", true, true, false));
        assert!(physical_name("enp3s0"));
        for virtual_name in ["veth123", "docker0", "virbr0", "lo", "wg-vpn"] {
            assert!(!physical_name(virtual_name));
        }
    }

    #[test]
    fn normalizes_hostname_hints_without_weakening_validation() {
        assert_eq!(
            hostname_hint("DESKTOP-123").as_deref(),
            Some("desktop-123.local")
        );
        assert_eq!(
            hostname_hint("Workstation.example.net").as_deref(),
            Some("workstation.local")
        );
        assert_eq!(hostname_hint(""), None);
        assert_eq!(hostname_hint("invalid host"), None);
    }

    #[test]
    fn checks_authenticated_peer_is_on_selected_private_subnet() {
        let addr = |s: &str| s.parse().unwrap();
        let subnet = |remote| same_subnet(addr("10.42.0.10"), addr("255.255.255.0"), addr(remote));
        assert!(subnet("10.42.0.20"));
        for rejected in [
            "10.42.1.20",
            "10.42.0.0",
            "10.42.0.255",
            "10.42.0.10",
            "169.254.0.1",
            "127.0.0.1",
            "0.0.0.0",
        ] {
            assert!(!subnet(rejected));
        }
    }
}
