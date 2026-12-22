use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    net::Ipv4Addr,
    path::Path,
};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
pub(super) struct Pairing {
    pub local: Ipv4Addr,
    pub tv: Ipv4Addr,
    pub port: u16,
    pub token: String,
}

impl Pairing {
    pub(super) fn new(local: Ipv4Addr, tv: Ipv4Addr, port: u16) -> Self {
        Self {
            local,
            tv,
            port,
            token: Uuid::new_v4().simple().to_string(),
        }
    }

    pub(super) fn link(&self) -> String {
        format!(
            "http://{}:{}/{}/manifest.json",
            self.local, self.port, self.token
        )
    }

    fn valid(&self, loopback: bool) -> bool {
        let addresses_valid = if loopback {
            self.local == Ipv4Addr::LOCALHOST && self.tv == Ipv4Addr::LOCALHOST
        } else {
            self.local.is_private() && self.tv.is_private() && self.local != self.tv
        };
        addresses_valid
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
        if !metadata.is_file() || metadata.len() > 512 {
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
            serde_json::from_reader(fs::File::open(path)?.take(512)).map_err(|_| invalid())?;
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
