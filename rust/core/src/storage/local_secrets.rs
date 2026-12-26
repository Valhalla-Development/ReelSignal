//! macOS owner-only credentials, deliberately independent of app signing identity.
//! As with the original Swift store, another process running as the same user
//! can read this file. Do not silently read or migrate existing Keychain entries.
use super::{Error, MAX_BYTES};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{
    ffi::CString,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};

const NAME: &std::ffi::CStr = c"local-secrets.json";
type Entries = Map<String, Value>;

fn vault(_: io::Error) -> Error {
    Error::Vault
}

fn directory(path: &Path) -> Result<File, Error> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(vault)?;
    let fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(vault)?;
    secure(&fd, true)?;
    // Directory lock remains stable across atomic file replacements. Released
    // when the descriptor is closed, including on error or process exit.
    if unsafe { libc::flock(fd.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(Error::Vault);
    }
    Ok(fd)
}

fn secure(file: &File, directory: bool) -> Result<(), Error> {
    let meta = file.metadata().map_err(vault)?;
    if meta.uid() != unsafe { libc::geteuid() }
        || (directory && !meta.is_dir())
        || (!directory && (!meta.is_file() || meta.nlink() != 1))
    {
        return Err(Error::Vault);
    }
    let mode = if directory { 0o700 } else { 0o600 };
    if meta.permissions().mode() & 0o777 != mode {
        file.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(vault)?;
    }
    Ok(())
}

fn openat(directory: &File, name: &std::ffi::CStr, flags: i32) -> io::Result<File> {
    let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn read(directory: &File) -> Result<Entries, Error> {
    let mut file = match openat(
        directory,
        NAME,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
    ) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(vault(error)),
    };
    secure(&file, false)?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(vault)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::SecretFormat);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::SecretFormat)
}

fn write(directory: &File, entries: &Entries) -> Result<(), Error> {
    let bytes = serde_json::to_vec(entries).map_err(|_| Error::SecretFormat)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::SecretFormat);
    }
    let name = CString::new(format!(".local-secrets-{}", uuid::Uuid::new_v4()))
        .map_err(|_| Error::Vault)?;
    let mut file = openat(
        directory,
        &name,
        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
    )
    .map_err(vault)?;
    let result = (|| {
        secure(&file, false)?;
        file.write_all(&bytes).map_err(vault)?;
        file.sync_all().map_err(vault)?;
        if unsafe {
            libc::renameat(
                directory.as_raw_fd(),
                name.as_ptr(),
                directory.as_raw_fd(),
                NAME.as_ptr(),
            )
        } != 0
        {
            return Err(Error::Vault);
        }
        Ok(())
    })();
    // Only our uniquely named temporary file; no effect after a successful rename.
    let _ = unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) };
    result
}

// Hold the directory lock only for one complete read. Decode each account
// independently so one malformed entry cannot prevent other connections.
pub(crate) struct Snapshot(Result<Entries, Error>);

impl Snapshot {
    pub(super) fn open(path: &Path) -> Self {
        Self(directory(path).and_then(|dir| read(&dir)))
    }

    pub(crate) fn secret<T: DeserializeOwned>(
        &mut self,
        account: &str,
    ) -> Result<Option<T>, Error> {
        self.0
            .as_mut()
            .map_err(|error| *error)?
            .remove(account)
            .map(|value| serde_json::from_value(value).map_err(|_| Error::SecretFormat))
            .transpose()
    }
}

pub(super) fn load<T: DeserializeOwned>(path: &Path, account: &str) -> Result<Option<T>, Error> {
    Snapshot::open(path).secret(account)
}

pub(super) fn save<T: Serialize>(path: &Path, account: &str, value: &T) -> Result<(), Error> {
    let dir = directory(path)?;
    let mut entries = read(&dir)?;
    entries.insert(
        account.to_owned(),
        serde_json::to_value(value).map_err(|_| Error::SecretFormat)?,
    );
    write(&dir, &entries)
}

pub(super) fn delete(path: &Path, account: &str) -> Result<(), Error> {
    let dir = directory(path)?;
    let mut entries = read(&dir)?;
    if entries.remove(account).is_some() {
        write(&dir, &entries)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn startup_snapshot_is_consistent_and_does_not_lock_subsequent_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        save(path, "first", &1).unwrap();
        save(path, "second", &2).unwrap();
        let mut snapshot = Snapshot::open(path);
        assert_eq!(snapshot.secret::<u32>("first").unwrap(), Some(1));
        save(path, "second", &3).unwrap();
        assert_eq!(snapshot.secret::<u32>("second").unwrap(), Some(2));
        assert_eq!(load::<u32>(path, "second").unwrap(), Some(3));
    }

    #[test]
    fn credentials_are_persistent_owner_only_and_independently_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("app");
        assert_eq!(load::<String>(&path, "one").unwrap(), None);
        save(&path, "one", &"fixture-one").unwrap();
        save(&path, "two", &"fixture-two").unwrap();
        let file = path.join("local-secrets.json");
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            load::<String>(&path, "one").unwrap().as_deref(),
            Some("fixture-one")
        );
        delete(&path, "one").unwrap();
        assert_eq!(load::<String>(&path, "one").unwrap(), None);
        assert_eq!(
            load::<String>(&path, "two").unwrap().as_deref(),
            Some("fixture-two")
        );
    }

    #[test]
    fn rejects_symlinks_hard_links_and_malformed_data_without_overwriting() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("app");
        let target = tmp.path().join("other");
        fs::write(&target, b"untouched").unwrap();
        fs::create_dir(&path).unwrap();
        let file = path.join("local-secrets.json");
        symlink(&target, &file).unwrap();
        assert!(save(&path, "one", &"fixture").is_err());
        fs::remove_file(&file).unwrap();
        fs::hard_link(&target, &file).unwrap();
        assert!(save(&path, "one", &"fixture").is_err());
        fs::remove_file(&file).unwrap();
        fs::write(&file, b"invalid").unwrap();
        assert!(save(&path, "one", &"fixture").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"invalid");
        assert_eq!(fs::read(&target).unwrap(), b"untouched");
        let link = tmp.path().join("app-link");
        symlink(&path, &link).unwrap();
        assert!(load::<String>(&link, "one").is_err());
    }

    #[test]
    fn concurrent_writes_do_not_lose_accounts() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("app");
        std::thread::scope(|scope| {
            for n in 0..8 {
                let path = &path;
                scope.spawn(move || save(path, &format!("fixture-{n}"), &n).unwrap());
            }
        });
        for n in 0..8 {
            assert_eq!(
                load::<u32>(&path, &format!("fixture-{n}")).unwrap(),
                Some(n)
            );
        }
    }
}
