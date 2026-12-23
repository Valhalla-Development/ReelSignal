use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    net::Ipv4Addr,
    path::Path,
};
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Pairing {
    pub local: Ipv4Addr,
    pub tv: Ipv4Addr,
    pub port: u16,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_host: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub advertise_local: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Pairing {
    pub(super) fn new(local: Ipv4Addr, tv: Ipv4Addr, port: u16) -> Self {
        Self {
            local,
            tv,
            port,
            token: Uuid::new_v4().simple().to_string(),
            local_host: None,
            peer_host: None,
            advertise_local: false,
        }
    }

    pub(super) fn link(&self) -> String {
        let host = self
            .local_host
            .clone()
            .unwrap_or_else(|| self.local.to_string());
        format!("http://{host}:{}/{}/manifest.json", self.port, self.token)
    }

    pub(super) fn with_hosts(mut self, local: &str, peer: &str) -> Self {
        self.local_host = super::lan::local_hostname(local);
        self.peer_host = super::lan::local_hostname(peer);
        self
    }

    // Resolve an explicitly chosen .local name to private addresses without
    // changing the saved token, fixed port, manifest URL, or legacy IP pairings.
    pub(super) async fn resolved(&self) -> Option<Self> {
        let local_name = self
            .local_host
            .clone()
            .unwrap_or_else(|| self.local.to_string());
        let peer_name = self
            .peer_host
            .clone()
            .unwrap_or_else(|| self.tv.to_string());
        let preferred = Some((self.local, self.tv));
        let (local, tv) = if self.advertise_local {
            // Our own alias is not advertised until the receiver is restored.
            // Find the eligible LAN from the peer instead of resolving ourselves.
            let (interfaces, peers) = tokio::join!(
                tauri::async_runtime::spawn_blocking(super::lan::interfaces),
                super::lan::private_addresses(&peer_name)
            );
            let locals: Vec<_> = interfaces
                .ok()?
                .into_iter()
                .map(|lan| lan.address)
                .collect();
            super::lan::routed_pair(&locals, &peers, preferred, super::lan::valid_route)?
        } else {
            super::lan::resolve_pair(&local_name, &peer_name, preferred).await?
        };
        Some(Self {
            local,
            tv,
            ..self.clone()
        })
    }

    fn valid(&self, loopback: bool) -> bool {
        let addresses_valid = if loopback {
            self.local == Ipv4Addr::LOCALHOST
                && self.tv == Ipv4Addr::LOCALHOST
                && self.local_host.is_none()
                && self.peer_host.is_none()
        } else {
            self.local.is_private() && self.tv.is_private() && self.local != self.tv
        };
        addresses_valid
            && (!self.advertise_local
                || (!loopback
                    && self
                        .local_host
                        .as_deref()
                        .is_some_and(super::advertise::is_generated_hostname)))
            && [&self.local_host, &self.peer_host].into_iter().all(|name| {
                name.as_ref()
                    .is_none_or(|name| super::lan::local_hostname(name).as_ref() == Some(name))
            })
            && self.port != 0
            && self.token.len() == 32
            && self.token.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    pub(super) fn load(path: &Path) -> io::Result<Option<Self>> {
        Self::load_scoped(path, false)
    }

    pub(super) fn load_loopback(path: &Path) -> io::Result<Option<Self>> {
        Self::load_scoped(path, true)
    }

    fn load_scoped(path: &Path, loopback: bool) -> io::Result<Option<Self>> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid saved Nuvio pairing");
        if !metadata.is_file() || metadata.len() > 1024 {
            return Err(invalid());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(invalid());
            }
        }
        let saved: Self =
            serde_json::from_reader(fs::File::open(path)?.take(1024)).map_err(|_| invalid())?;
        saved
            .valid(loopback)
            .then_some(saved)
            .map(Some)
            .ok_or_else(invalid)
    }

    pub(super) fn save(&self, path: &Path) -> io::Result<()> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    }

    pub(super) fn forget(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_host_link_remains_identical_when_addresses_change() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pairing.json");
        let pairing = Pairing::new(
            "10.42.0.10".parse().unwrap(),
            "10.42.0.20".parse().unwrap(),
            52000,
        )
        .with_hosts("Test-Computer.LOCAL.", "Playback-Device.local");
        pairing.save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        let persisted = Pairing::load(&path).unwrap().unwrap();
        assert!(persisted == pairing);
        assert!(
            persisted
                .link()
                .starts_with("http://test-computer.local:52000/")
        );
        assert_eq!(
            persisted.peer_host.as_deref(),
            Some("playback-device.local")
        );
        let rebound = Pairing {
            local: "10.42.1.11".parse().unwrap(),
            tv: "10.42.1.21".parse().unwrap(),
            ..persisted.clone()
        };
        assert_eq!(rebound.link(), pairing.link());
        assert!(rebound.token == pairing.token);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(Pairing::load_loopback(&path).is_err());
    }

    #[test]
    fn app_advertised_hostname_and_port_persist_without_using_the_secret_as_name() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("pairing.json");
        let mut pair = Pairing::new(
            "10.42.0.10".parse().unwrap(),
            "10.42.0.20".parse().unwrap(),
            52000,
        );
        let hostname = super::super::advertise::new_hostname();
        pair.local_host = Some(hostname.clone());
        pair.peer_host = Some("playback-device.local".into());
        pair.advertise_local = true;
        assert!(!hostname.contains(&pair.token));
        pair.save(&file).unwrap();
        let restored = Pairing::load(&file).unwrap().unwrap();
        assert!(restored.advertise_local);
        let rebound = Pairing {
            local: "10.42.1.10".parse().unwrap(),
            tv: "10.42.1.20".parse().unwrap(),
            ..restored
        };
        assert_eq!(rebound.link(), pair.link());
        assert_eq!(rebound.token, pair.token);
        assert!(Pairing::load_loopback(&file).is_err());
        assert!(
            !Pairing {
                local_host: Some("unrelated.local".into()),
                ..pair
            }
            .valid(false)
        );
    }

    #[test]
    fn old_numeric_pairings_keep_identical_wire_link_and_format() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pairing.json");
        let pairing = Pairing::new(
            "10.42.0.10".parse().unwrap(),
            "10.42.0.20".parse().unwrap(),
            52000,
        );
        pairing.save(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(json.get("local_host").is_none());
        assert!(json.get("peer_host").is_none());
        let restored = Pairing::load(&path).unwrap().unwrap();
        assert_eq!(restored.link(), pairing.link());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn hostnames_are_canonical_local_dns_names_only() {
        assert_eq!(
            super::super::lan::local_hostname("Test-PC.LOCAL."),
            Some("test-pc.local".to_owned())
        );
        for invalid in [
            "http://example.local",
            "external.example",
            "a..local",
            "-a.local",
            "a-.local",
            "a.local/path",
            "127.0.0.1",
            "local",
        ] {
            assert!(
                super::super::lan::local_hostname(invalid).is_none(),
                "{invalid}"
            );
        }
        let mut pairing = Pairing::new(
            "10.42.0.10".parse().unwrap(),
            "10.42.0.20".parse().unwrap(),
            52000,
        );
        pairing.local_host = Some("outside.example".to_owned());
        assert!(!pairing.valid(false));
    }
}
