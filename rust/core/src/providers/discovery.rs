//! Bounded, credential-free discovery using the servers' advertised protocols.
use crate::Source;
use if_addrs::{IfAddr, get_if_addrs};
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{net::UdpSocket, task::JoinSet, time::timeout};
use url::{Host, Url};

const DISCOVERY_WINDOW: Duration = Duration::from_secs(2);
const MAX_SERVERS: usize = 16;
const KODI_SERVICE: &str = "_xbmc-jsonrpc-h._tcp.local.";

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub address: Url,
    #[serde(skip)]
    pub(crate) id: String,
}

#[derive(Clone, Copy)]
struct Lan {
    ip: Ipv4Addr,
    mask: Ipv4Addr,
}

impl Lan {
    fn broadcast(self) -> Ipv4Addr {
        (u32::from(self.ip) | !u32::from(self.mask)).into()
    }

    fn contains(self, ip: Ipv4Addr) -> bool {
        let mask = u32::from(self.mask);
        ip.is_private()
            && (u32::from(ip) & mask) == (u32::from(self.ip) & mask)
            && ip != self.broadcast()
            && u32::from(ip) != u32::from(self.ip) & mask
    }
}

fn lans() -> Vec<Lan> {
    get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|interface| interface.is_oper_up() && !interface.is_p2p())
        .filter_map(|interface| match interface.addr {
            IfAddr::V4(address)
                if address.ip.is_private() && address.netmask != Ipv4Addr::UNSPECIFIED =>
            {
                Some(Lan {
                    ip: address.ip,
                    mask: address.netmask,
                })
            }
            _ => None,
        })
        .take(8)
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Announcement {
    id: String,
    name: String,
    address: String,
}

fn name(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect()
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn announcement(body: &[u8], peer: SocketAddr, lan: Lan) -> Option<Server> {
    let reply: Announcement = serde_json::from_slice(body).ok()?;
    let address = super::server_url(&reply.address)?;
    let Host::Ipv4(ip) = address.host()? else {
        return None;
    };
    // Do not follow arbitrary advertised URLs, hostnames, or off-LAN endpoints.
    if peer.ip() != std::net::IpAddr::V4(ip) || !lan.contains(ip) || !valid_id(&reply.id) {
        return None;
    }
    Some(Server {
        name: name(&reply.name),
        address,
        id: reply.id,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PublicInfo {
    id: String,
    product_name: Option<String>,
}

pub(crate) async fn public_id(
    client: &reqwest::Client,
    address: &Url,
    source: Source,
) -> Option<String> {
    let response = client
        .get(super::append(address, &["System", "Info", "Public"]))
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let info: PublicInfo = super::decode_limited(response, source.name(), 64 * 1024)
        .await
        .ok()?;
    let valid_product = info.product_name.as_deref().is_none_or(|product| {
        product
            .to_ascii_lowercase()
            .contains(&source.name().to_ascii_lowercase())
    });
    (valid_id(&info.id) && valid_product).then_some(info.id)
}

pub(crate) fn emby_address(address: &Url) -> Url {
    if address.path().trim_end_matches('/').rsplit('/').next() == Some("emby") {
        address.clone()
    } else {
        super::append(address, &["emby"])
    }
}

async fn broadcast(lan: Lan, query: &'static [u8]) -> Vec<Server> {
    let Ok(socket) = UdpSocket::bind((lan.ip, 0)).await else {
        return Vec::new();
    };
    if socket.set_broadcast(true).is_err()
        || socket
            .send_to(query, (lan.broadcast(), 7359))
            .await
            .is_err()
    {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut packet = [0; 4096];
    let _ = timeout(DISCOVERY_WINDOW, async {
        while found.len() < MAX_SERVERS {
            let Ok((n, peer)) = socket.recv_from(&mut packet).await else {
                break;
            };
            if let Some(server) = announcement(&packet[..n], peer, lan)
                && !found.contains(&server)
            {
                found.push(server);
            }
        }
    })
    .await;
    found
}

fn candidates(mut found: Vec<Server>, saved_id: Option<&str>) -> Vec<Server> {
    if let Some(id) = saved_id {
        // A full receive buffer may hide a second address for the same ID.
        // A partial list is useful for the picker, but cannot prove uniqueness.
        if found.len() >= MAX_SERVERS {
            return Vec::new();
        }
        found.retain(|server| server.id == id);
    }
    found.sort_by(|a, b| (&a.id, a.address.as_str()).cmp(&(&b.id, b.address.as_str())));
    found.dedup_by(|a, b| a.id == b.id && a.address == b.address);
    found.truncate(MAX_SERVERS);
    found
}

pub(crate) async fn rediscover(source: Source, saved_id: &str) -> Vec<Server> {
    let lans = tokio::task::spawn_blocking(lans).await.unwrap_or_default();
    media_browser(source, &lans, Some(saved_id)).await
}

async fn media_browser(source: Source, lans: &[Lan], saved_id: Option<&str>) -> Vec<Server> {
    let query: &[u8] = match source {
        Source::Jellyfin => b"who is JellyfinServer?",
        Source::Emby => b"who is EmbyServer?",
        _ => return Vec::new(),
    };
    let mut jobs = JoinSet::new();
    for &lan in lans {
        jobs.spawn(broadcast(lan, query));
    }
    let mut found = Vec::new();
    while let Some(result) = jobs.join_next().await {
        if let Ok(servers) = result {
            found.extend(servers);
        }
    }
    let found = candidates(found, saved_id);
    // Verify the advertised identity against the actual public HTTP endpoint
    // before presenting the server or considering a replacement address.
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
    else {
        return Vec::new();
    };
    let mut checks = JoinSet::new();
    for server in found {
        let client = client.clone();
        checks.spawn(async move {
            let address = if source == Source::Emby {
                emby_address(&server.address)
            } else {
                server.address.clone()
            };
            (public_id(&client, &address, source).await.as_deref() == Some(&server.id))
                .then_some(server)
        });
    }
    let mut verified = Vec::new();
    while let Some(result) = checks.join_next().await {
        if let Ok(Some(server)) = result {
            verified.push(server);
        }
    }
    verified
}

async fn kodi(lans: &[Lan]) -> Vec<Server> {
    let Ok(daemon) = ServiceDaemon::new() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    if daemon.disable_interface(IfKind::All).is_ok()
        && daemon
            .enable_interface(
                lans.iter()
                    .map(|lan| IfKind::Addr(lan.ip.into()))
                    .collect::<Vec<_>>(),
            )
            .is_ok()
        && let Ok(events) = daemon.browse(KODI_SERVICE)
    {
        let _ = timeout(DISCOVERY_WINDOW, async {
            while found.len() < MAX_SERVERS {
                let Ok(event) = events.recv_async().await else {
                    break;
                };
                let ServiceEvent::ServiceResolved(service) = event else {
                    continue;
                };
                for ip in service.get_addresses_v4() {
                    if !lans.iter().any(|lan| lan.contains(ip)) || service.get_port() == 0 {
                        continue;
                    }
                    let Ok(address) = Url::parse(&format!("http://{ip}:{}", service.get_port()))
                    else {
                        continue;
                    };
                    let display = service
                        .get_fullname()
                        .trim_end_matches(KODI_SERVICE)
                        .trim_end_matches('.');
                    let server = Server {
                        name: name(display),
                        address,
                        id: String::new(),
                    };
                    if !found.contains(&server) {
                        found.push(server);
                    }
                    if found.len() >= MAX_SERVERS {
                        break;
                    }
                }
            }
        })
        .await;
    }
    let _ = daemon.shutdown();
    found
}

/// Discover once when a user opens connection setup.
pub async fn discover(source: Source) -> Vec<Server> {
    let lans = tokio::task::spawn_blocking(lans).await.unwrap_or_default();
    if lans.is_empty() {
        return Vec::new();
    }
    let mut servers = match source {
        Source::Jellyfin | Source::Emby => media_browser(source, &lans, None).await,
        Source::Kodi => kodi(&lans).await,
        _ => Vec::new(),
    };
    servers.sort_by(|a, b| (&a.name, a.address.as_str()).cmp(&(&b.name, b.address.as_str())));
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_discovery_can_populate_the_picker_but_cannot_replace_a_saved_address() {
        let mut replies: Vec<_> = (0..=MAX_SERVERS)
            .map(|n| Server {
                name: "Fixture".into(),
                id: if n >= MAX_SERVERS - 1 {
                    "saved"
                } else {
                    "other"
                }
                .into(),
                address: Url::parse(&format!("http://192.168.1.10:{}", 8000 + n)).unwrap(),
            })
            .collect();
        let picker = candidates(replies.clone(), None);
        assert_eq!(picker.len(), MAX_SERVERS);
        assert_eq!(picker.iter().filter(|s| s.id == "saved").count(), 1);
        assert!(candidates(replies.clone(), Some("saved")).is_empty());
        replies.pop();
        assert!(candidates(replies.clone(), Some("saved")).is_empty());
        replies.remove(0);
        assert_eq!(candidates(replies, Some("saved")).len(), 1);
    }

    #[test]
    fn discovery_rejects_redirected_addresses_and_preserves_base_path() {
        let lan = Lan {
            ip: Ipv4Addr::new(192, 168, 1, 2),
            mask: Ipv4Addr::new(255, 255, 255, 0),
        };
        let peer = "192.168.1.7:7359".parse().unwrap();
        let body = |address: &str| {
            serde_json::json!({"Id":"server-id","Name":"My server","Address":address}).to_string()
        };
        let server =
            announcement(body("http://192.168.1.7:8096/media").as_bytes(), peer, lan).unwrap();
        assert_eq!(server.address.path(), "/media");
        for bad in [
            "https://remote.example",
            "http://192.168.1.8:8096",
            "http://192.168.1.7?token=secret",
            "http://user@192.168.1.7",
        ] {
            assert!(announcement(body(bad).as_bytes(), peer, lan).is_none());
        }
        assert!(
            announcement(
                body("http://192.168.2.7").as_bytes(),
                "192.168.2.7:7359".parse().unwrap(),
                lan
            )
            .is_none()
        );
    }
}
