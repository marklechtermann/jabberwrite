//! Finds, downloads and verifies releases. The release workflow publishes `latest.json` and signs
//! every package with a minisign key, whose public half is built in here.

use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

const LATEST: &str =
    "https://github.com/marklechtermann/jabberwrite/releases/latest/download/latest.json";
/// minisign public key file, base64 encoded. Changing it cuts off every installed version.
const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDVFMjk5REE0QTM2MDlGQzkKUldUSm4yQ2pwSjBwWGloOEdNMitXSWJDS0tSeDVLSXQxZ2xOTDg4dG9sbnNFMFc1YjVaeEU4L0kK";

/// `latest.json`; Jabberwrite up to 0.1.41 reads the same file.
#[derive(Deserialize)]
struct Latest {
    version: String,
    platforms: HashMap<String, Package>,
}

#[derive(Clone, Debug, Deserialize)]
struct Package {
    url: String,
    /// Content of the `.sig` file: a minisign signature, base64 encoded.
    signature: String,
}

/// A release newer than the running version.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    package: Package,
}

/// The latest release if it is newer than `current`. `targets` are the names its package may
/// have in `latest.json`, best one first.
pub fn newer_than(current: &str, targets: &[&str]) -> Result<Option<Release>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let text = agent
        .get(LATEST)
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .map_err(|e| e.to_string())?;
    select(&text, current, targets)
}

fn select(latest: &str, current: &str, targets: &[&str]) -> Result<Option<Release>, String> {
    let mut latest: Latest = serde_json::from_str(latest).map_err(|e| e.to_string())?;
    let version = latest.version.trim_start_matches('v').to_string();
    let parse = |v: &str| Version::parse(v).map_err(|e| format!("version {v}: {e}"));
    if parse(&version)? <= parse(current)? {
        return Ok(None);
    }
    let package = targets
        .iter()
        .find_map(|target| latest.platforms.remove(*target))
        .ok_or_else(|| format!("Version {version} has no package for this system."))?;
    Ok(Some(Release { version, package }))
}

impl Release {
    /// Download the package and check its signature. `progress` receives percent.
    pub fn download(&self, progress: impl Fn(u64)) -> Result<Vec<u8>, String> {
        let error = |e: &dyn std::fmt::Display| format!("downloading the update: {e}");
        let mut response = ureq::get(&self.package.url).call().map_err(|e| error(&e))?;
        let total = response.body().content_length();
        let mut reader = response.body_mut().as_reader();
        let mut bytes = Vec::new();
        let mut buffer = vec![0u8; 1 << 16];
        let mut reported = None;
        loop {
            let n = reader.read(&mut buffer).map_err(|e| error(&e))?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..n]);
            let percent = total.map(|t| (bytes.len() as u64 * 100 / t.max(1)).min(100));
            if percent != reported {
                reported = percent;
                if let Some(percent) = percent {
                    progress(percent);
                }
            }
        }
        verify(&bytes, &self.package.signature, PUBLIC_KEY)?;
        Ok(bytes)
    }
}

fn verify(bytes: &[u8], signature: &str, public_key: &str) -> Result<(), String> {
    let decode = |text: &str| {
        BASE64_STANDARD
            .decode(text.trim())
            .map_err(|e| e.to_string())
            .and_then(|b| String::from_utf8(b).map_err(|e| e.to_string()))
    };
    let check = || {
        let key = PublicKey::decode(&decode(public_key)?).map_err(|e| e.to_string())?;
        let signature = Signature::decode(&decode(signature)?).map_err(|e| e.to_string())?;
        // `true`: accept signatures in the format `tauri signer` and cargo-packager write.
        key.verify(bytes, &signature, true)
            .map_err(|e| e.to_string())
    };
    check().map_err(|e| format!("The update has no valid signature: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
        "version": "0.2.0",
        "notes": "",
        "pub_date": "2026-12-29T00:00:00Z",
        "platforms": {
            "linux-x86_64": { "signature": "a", "url": "https://example.com/a" },
            "linux-x86_64-deb": { "signature": "b", "url": "https://example.com/b" }
        }
    }"#;

    #[test]
    fn picks_the_first_matching_package_of_a_newer_release() {
        let release = select(JSON, "0.1.41", &["linux-x86_64-appimage", "linux-x86_64"])
            .unwrap()
            .unwrap();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.package.url, "https://example.com/a");
        assert!(select(JSON, "0.1.41", &["windows-x86_64"]).is_err());
    }

    #[test]
    fn ignores_the_same_and_older_releases() {
        for current in ["0.2.0", "0.10.0"] {
            assert!(select(JSON, current, &["linux-x86_64"]).unwrap().is_none());
        }
    }

    #[test]
    fn the_built_in_key_is_valid() {
        let text = BASE64_STANDARD.decode(PUBLIC_KEY).unwrap();
        assert!(PublicKey::decode(std::str::from_utf8(&text).unwrap()).is_ok());
    }

    #[test]
    fn only_signed_packages_are_accepted() {
        // Made for this test with `cargo packager signer generate` and `sign`; the secret half
        // was thrown away.
        const KEY: &str = include_str!("testdata/key.pub");
        const SIGNATURE: &str = include_str!("testdata/package.sig");
        const PACKAGE: &[u8] = include_bytes!("testdata/package");
        assert_eq!(verify(PACKAGE, SIGNATURE, KEY), Ok(()));
        assert!(verify(b"something else", SIGNATURE, KEY).is_err());
        assert!(verify(PACKAGE, SIGNATURE, PUBLIC_KEY).is_err());
        assert!(verify(PACKAGE, "", KEY).is_err());
    }
}
