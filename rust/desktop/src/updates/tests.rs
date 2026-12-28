use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::{Cursor, Read, Write},
    net::{SocketAddr, TcpListener},
};
use tauri::test::{mock_builder, mock_context, noop_assets};

fn fixture_server(body: impl Into<Vec<u8>>) -> SocketAddr {
    let body = body.into();
    let length = body.len();
    fixture_with_length(body, length)
}

fn fixture_with_length(body: Vec<u8>, length: usize) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0; 1];
            client.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            length
        )
        .unwrap();
        client.write_all(&body).unwrap();
    });
    address
}

fn updater(
    public_key: &str,
    endpoint: SocketAddr,
    package: Package,
    arch: &str,
) -> (tauri::App<tauri::test::MockRuntime>, Updater) {
    updater_at(public_key, endpoint, package, arch, None)
}

fn updater_at(
    public_key: &str,
    endpoint: SocketAddr,
    package: Package,
    arch: &str,
    executable: Option<&std::path::Path>,
) -> (tauri::App<tauri::test::MockRuntime>, Updater) {
    let mut context = mock_context(noop_assets());
    context.package_info_mut().version = "0.1.12".parse().unwrap();
    context.config_mut().plugins.0.insert(
        "updater".into(),
        json!({
            "pubkey": public_key,
            "requireSignedVersion": true,
            "dangerousInsecureTransportProtocol": true,
        }),
    );
    let app = mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .unwrap();
    let mut builder = app
        .updater_builder()
        .target(package.target(arch))
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .endpoints(vec![
            Url::parse(&format!("http://{endpoint}/latest.json")).unwrap(),
        ])
        .unwrap();
    if let Some(executable) = executable {
        builder = builder.executable_path(executable);
    }
    (app, builder.build().unwrap())
}

fn fixture_manifest(package: Package, arch: &str, version: &str, signature: &str) -> Value {
    let name = package.filename(version, arch);
    json!({
        "version": version,
        "platforms": {
            package.target(arch): {
                "url": format!("{RELEASES}/download/v{version}/{name}"),
                "signature": signature
            }
        }
    })
}

fn signed_fixture(payload: &[u8], version: &str) -> (String, String) {
    let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let public_key = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
    let signature = minisign::sign(
        Some(&pair.pk),
        &pair.sk,
        Cursor::new(payload),
        Some(&format!("version:{version}")),
        None,
    )
    .unwrap();
    (public_key, STANDARD.encode(signature.to_string()))
}

#[tokio::test]
async fn picks_each_package_and_architecture_with_a_version_bound_signature() {
    let version = "1.0.0-rc.1";
    assert!(semver::Version::parse(version).unwrap() > semver::Version::parse("0.1.12").unwrap());
    let payload = b"staged ReelSignal updater fixture";
    let (public_key, signature) = signed_fixture(payload, version);
    for (package, arch) in [
        (Package::Mac, "aarch64"),
        (Package::Mac, "x86_64"),
        (Package::Nsis, "aarch64"),
        (Package::Nsis, "x86_64"),
        (Package::Deb, "aarch64"),
        (Package::Deb, "x86_64"),
        (Package::Rpm, "aarch64"),
        (Package::Rpm, "x86_64"),
        (Package::AppImage, "aarch64"),
        (Package::AppImage, "x86_64"),
    ] {
        let data = fixture_manifest(package, arch, version, &signature);
        let endpoint = fixture_server(data.to_string());
        let (_app, updater) = updater(&public_key, endpoint, package, arch);
        let mut update = check_package(&updater, package, arch)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(update.version, version);
        assert_eq!(update.timeout, Some(Duration::from_secs(600)));
        assert_eq!(
            update
                .download_url
                .path_segments()
                .unwrap()
                .next_back()
                .unwrap(),
            package.filename(version, arch)
        );
        let endpoint = fixture_server(payload.to_vec());
        update.download_url = Url::parse(&format!("http://{endpoint}/package")).unwrap();
        assert_eq!(update.download(|_, _| {}, || {}).await.unwrap(), payload);
        let endpoint = fixture_server(b"wrong package bytes".to_vec());
        update.download_url = Url::parse(&format!("http://{endpoint}/package")).unwrap();
        assert!(update.download(|_, _| {}, || {}).await.is_err());
        update.version = "1.0.0".into();
        assert!(update.verify(payload).is_err());
        update.version = version.into();
        update.signature = "invalid".into();
        assert!(update.verify(payload).is_err());
    }
}

#[tokio::test]
async fn interrupted_and_stalled_downloads_allow_retry_of_the_same_signed_update() {
    let package = Package::Deb;
    let arch = "x86_64";
    let version = "1.0.0-rc.1";
    let payload = b"verified package";
    let (key, signature) = signed_fixture(payload, version);
    let manifest = fixture_manifest(package, arch, version, &signature);
    let endpoint = fixture_server(manifest.to_string());
    let (_app, updater) = updater(&key, endpoint, package, arch);
    let mut update = check_package(&updater, package, arch)
        .await
        .unwrap()
        .unwrap();
    let url = |addr| Url::parse(&format!("http://{addr}/package")).unwrap();
    let truncated = fixture_with_length(payload[..5].to_vec(), payload.len());
    update.download_url = url(truncated);
    let mut finished = false;
    assert!(
        update
            .download(|_, _| {}, || finished = true)
            .await
            .is_err()
    );
    assert!(!finished);

    // The listener keeps the connection open without returning any headers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    update.download_url = url(silent.local_addr().unwrap());
    update.timeout = Some(Duration::from_millis(150));
    let stalled = tokio::time::timeout(
        Duration::from_secs(3),
        update.download(|_, _| {}, || finished = true),
    )
    .await
    .expect("the updater must enforce its own deadline");
    assert!(matches!(stalled, Err(Error::Reqwest(error)) if error.is_timeout()));
    assert!(!finished);
    update.timeout = Some(Duration::from_secs(3));
    update.download_url = url(fixture_server(payload.to_vec()));
    assert_eq!(
        update
            .download(|_, _| {}, || finished = true)
            .await
            .unwrap(),
        payload
    );
    assert!(finished);
}

#[tokio::test]
async fn distinguishes_current_incompatible_missing_and_network_errors() {
    let package = Package::Rpm;
    let arch = "aarch64";
    let mut mismatch = fixture_manifest(package, arch, "1.0.0-rc.1", "unused");
    mismatch["platforms"][package.target(arch)]["url"] =
        fixture_manifest(Package::Deb, arch, "1.0.0-rc.1", "unused")["platforms"]
            [Package::Deb.target(arch)]["url"]
            .clone();
    let cases = [
        (json!({"version": "0.1.12", "platforms": {}}), None),
        (
            fixture_manifest(Package::Deb, arch, "1.0.0-rc.1", "unused"),
            Some("A newer release has no package for this installation."),
        ),
        (
            mismatch,
            Some("The update feed lists an unexpected package for this installation."),
        ),
    ];
    for (data, message) in cases {
        let endpoint = fixture_server(data.to_string());
        let (_app, updater) = updater("unused", endpoint, package, arch);
        match message {
            Some(message) => assert_eq!(
                check_package(&updater, package, arch).await.err(),
                Some(message)
            ),
            None => assert!(
                check_package(&updater, package, arch)
                    .await
                    .unwrap()
                    .is_none()
            ),
        }
    }
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = socket.local_addr().unwrap();
    drop(socket);
    let (_app, updater) = updater("unused", endpoint, package, arch);
    assert_eq!(
        check_package(&updater, package, arch).await.err(),
        Some("Could not check for updates. Try again later.")
    );
}

#[tokio::test]
async fn verifies_staged_release_assets_when_supplied() {
    let Some(directory) = std::env::var_os("REELSIGNAL_STAGED_UPDATES") else {
        return;
    };
    let dir = std::path::PathBuf::from(directory);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(dir.join("latest.json")).unwrap()).unwrap();
    let key = std::fs::read_to_string(dir.join("test-pubkey")).unwrap();
    for (target, asset) in manifest["platforms"].as_object().unwrap() {
        let (package, arch) = if let Some(arch) = target.strip_prefix("darwin-") {
            (Package::Mac, arch)
        } else if let Some(arch) = target
            .strip_prefix("windows-")
            .and_then(|target| target.strip_suffix("-nsis"))
        {
            (Package::Nsis, arch)
        } else if let Some(arch) = target
            .strip_prefix("linux-")
            .and_then(|target| target.strip_suffix("-deb"))
        {
            (Package::Deb, arch)
        } else if let Some(arch) = target
            .strip_prefix("linux-")
            .and_then(|target| target.strip_suffix("-rpm"))
        {
            (Package::Rpm, arch)
        } else if let Some(arch) = target
            .strip_prefix("linux-")
            .and_then(|target| target.strip_suffix("-appimage"))
        {
            (Package::AppImage, arch)
        } else {
            panic!("Unexpected fixture target: {target}");
        };
        // Exercise the normal check-and-download path. Checking the manifest
        // also initializes the updater's TLS provider before the first download.
        let endpoint = fixture_server(manifest.to_string());
        let (_app, updater) = updater(key.trim(), endpoint, package, arch);
        let mut update = check_package(&updater, package, arch)
            .await
            .unwrap()
            .unwrap();
        let url = Url::parse(asset["url"].as_str().unwrap()).unwrap();
        assert!(package.accepts(&update.version, arch, &url));
        assert_eq!(update.download_url, url);
        // Older signed Mac manifests use architecture-specific archives.
        // Read the exact file selected and validated by the production updater.
        let filename = url.path_segments().unwrap().next_back().unwrap();
        let bytes = std::fs::read(dir.join(filename)).unwrap();
        let endpoint = fixture_server(bytes.clone());
        update.download_url = Url::parse(&format!("http://{endpoint}/package")).unwrap();
        assert_eq!(update.download(|_, _| {}, || {}).await.unwrap(), bytes);
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn installs_verified_macos_archive_over_a_disposable_bundle() {
    use std::{fs, path::PathBuf, process::Command};
    let (Some(directory), Some(previous)) = (
        std::env::var_os("REELSIGNAL_STAGED_UPDATES"),
        std::env::var_os("REELSIGNAL_MACOS_PREVIOUS_APP"),
    ) else {
        return;
    };
    let dir = PathBuf::from(directory);
    let manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("latest.json")).unwrap()).unwrap();
    let version = manifest["version"].as_str().unwrap();
    let key = fs::read_to_string(dir.join("test-pubkey")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let bundle = temp.path().join("ReelSignal.app");
    assert!(
        Command::new("/usr/bin/ditto")
            .arg(previous)
            .arg(&bundle)
            .status()
            .unwrap()
            .success()
    );
    let version_at = || {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleShortVersionString", "raw"])
            .arg(bundle.join("Contents/Info.plist"))
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    assert_eq!(version_at(), "0.1.12");
    let executable = bundle.join("Contents/MacOS/reelsignal");
    let endpoint = fixture_server(manifest.to_string());
    let (_app, updater) = updater_at(
        key.trim(),
        endpoint,
        Package::Mac,
        "aarch64",
        Some(&executable),
    );
    let mut update = check_package(&updater, Package::Mac, "aarch64")
        .await
        .unwrap()
        .unwrap();
    assert!(update.install(b"tampered").is_err());
    assert_eq!(version_at(), "0.1.12");
    let filename = update
        .download_url
        .path_segments()
        .unwrap()
        .next_back()
        .unwrap();
    let bytes = fs::read(dir.join(filename)).unwrap();
    let endpoint = fixture_server(bytes);
    update.download_url = Url::parse(&format!("http://{endpoint}/package")).unwrap();
    let verified = update.download(|_, _| {}, || {}).await.unwrap();
    update.install(verified).unwrap();
    assert_eq!(version_at(), version);
    assert!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(bundle)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn manual_downloads_preserve_existing_files_and_leave_no_partial_packages() {
    for package in [Package::Deb, Package::Rpm] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let name = package.filename("1.0.0-rc.1", "aarch64");
        assert_eq!(
            persist_verified_download(&dir.join("missing"), &name, b"package"),
            Err(SAVE_FAILED)
        );
        let path = persist_verified_download(dir, &name, b"first package").unwrap();
        assert_eq!(path, dir.join(&name));
        let error = persist_verified_download(dir, &name, b"second package").unwrap_err();
        assert!(error.contains("already in Downloads"));
        assert_eq!(std::fs::read(path).unwrap(), b"first package");
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    }
}

#[test]
fn universal_mac_update_keeps_both_architectures_and_rejects_mismatched_packages() {
    let version = "1.0.0-rc.1";
    let make_url =
        |filename: &str| Url::parse(&format!("{RELEASES}/download/v{version}/{filename}")).unwrap();
    let universal = make_url("ReelSignal-v1.0.0-rc.1-darwin-universal.app.tar.gz");
    for arch in ["aarch64", "x86_64"] {
        assert!(Package::Mac.accepts(version, arch, &universal));
        let legacy = make_url(&format!("ReelSignal-v{version}-darwin-{arch}.app.tar.gz"));
        assert!(Package::Mac.accepts(version, arch, &legacy));
        assert!(!Package::Nsis.accepts(version, arch, &universal));
    }
    let intel = make_url("ReelSignal-v1.0.0-rc.1-darwin-x86_64.app.tar.gz");
    assert!(!Package::Mac.accepts(version, "aarch64", &intel));
    assert!(!Package::Mac.accepts("1.0.0", "aarch64", &universal));
}
