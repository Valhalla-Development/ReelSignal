//! Keep the public, route-scoped application credential out of source and the webview.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_MOVIER").is_none()
        || env::var_os("CARGO_FEATURE_MOVIER_LOCAL").is_some()
    {
        return;
    }
    println!("cargo:rerun-if-env-changed=REELSIGNAL_MOVIER_KEY");
    let key = env::var("REELSIGNAL_MOVIER_KEY").unwrap_or_default();
    let valid = key.strip_prefix("rsapp_").is_some_and(|v| {
        v.len() == 43
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    });
    if !(valid || key.is_empty() && env::var("PROFILE").as_deref() == Ok("debug")) {
        panic!("Hosted builds require a scoped Movier application credential.");
    }
    println!("cargo:rerun-if-env-changed=REELSIGNAL_TMDB_KEY");
    let provider = env::var("REELSIGNAL_TMDB_KEY").unwrap_or_default();
    let value = provider.trim();
    let (bearer, token) = match value.split_once(' ') {
        Some((prefix, token)) if prefix.eq_ignore_ascii_case("bearer") || prefix == "v4" => {
            (true, token.trim())
        }
        Some(("v3", token)) => (false, token),
        _ => (false, value),
    };
    let v3 = !bearer
        && token.len() == 32
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    let v4 = !value.starts_with("v3 ")
        && (32..=2048).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.~+/=-".contains(&b));
    let provider_valid = v3 || v4;
    if !(provider_valid || provider.is_empty() && env::var("PROFILE").as_deref() == Ok("debug")) {
        panic!("Hosted builds require a TMDB credential.");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::write(out.join("catalogue.bin"), key).expect("Cannot stage catalogue resource");
    fs::write(out.join("catalogue-tmdb.bin"), provider).expect("Cannot stage provider resource");
}
