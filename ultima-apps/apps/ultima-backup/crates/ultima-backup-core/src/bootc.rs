//! Atomic system rollback points: `bootc status --format=json` (host-v1 schema), with
//! `rpm-ostree status --json` as the fallback when bootc refuses to run unprivileged.

use crate::command::CommandSpec;
use serde::{Deserialize, Serialize};

/// Where a deployment sits in the boot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    /// Downloaded update that boots next.
    Staged,
    /// Running now.
    Booted,
    /// The previous system: what "Roll Back" switches to.
    Rollback,
    /// Kept, but not the rollback target.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deployment {
    pub slot: Slot,
    /// Image reference, e.g. `ghcr.io/paralelreverse/ultima-atomic-main:latest`.
    pub image: Option<String>,
    pub version: Option<String>,
    /// RFC 3339.
    pub timestamp: Option<String>,
    pub digest: Option<String>,
    pub checksum: Option<String>,
    pub pinned: bool,
}

impl Deployment {
    /// `sha256:0123456789ab`, short enough for a subtitle.
    pub fn short_digest(&self) -> Option<String> {
        let d = self.digest.as_deref().or(self.checksum.as_deref())?;
        let (algo, hex) = d.split_once(':').unwrap_or(("", d));
        let short: String = hex.chars().take(12).collect();
        Some(if algo.is_empty() {
            short
        } else {
            format!("{algo}:{short}")
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct BootcStatus {
    /// Staged first, then booted, rollback, others.
    pub deployments: Vec<Deployment>,
    /// A rollback was requested and takes effect on the next restart.
    pub rollback_queued: bool,
}

impl BootcStatus {
    pub fn booted(&self) -> Option<&Deployment> {
        self.deployments.iter().find(|d| d.slot == Slot::Booted)
    }

    pub fn rollback_target(&self) -> Option<&Deployment> {
        self.deployments.iter().find(|d| d.slot == Slot::Rollback)
    }

    pub fn staged(&self) -> Option<&Deployment> {
        self.deployments.iter().find(|d| d.slot == Slot::Staged)
    }
}

pub fn status_command() -> CommandSpec {
    CommandSpec::new("bootc").args(["status", "--format=json", "--format-version=1"])
}

pub fn rpm_ostree_status_command() -> CommandSpec {
    CommandSpec::new("rpm-ostree").args(["status", "--json"])
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostJson {
    #[serde(default)]
    status: Option<HostStatusJson>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostStatusJson {
    #[serde(default)]
    booted: Option<EntryJson>,
    #[serde(default)]
    staged: Option<EntryJson>,
    #[serde(default)]
    rollback: Option<EntryJson>,
    #[serde(default)]
    other_deployments: Vec<EntryJson>,
    #[serde(default)]
    rollback_queued: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryJson {
    #[serde(default)]
    image: Option<ImageStatusJson>,
    #[serde(default)]
    ostree: Option<OstreeJson>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageStatusJson {
    #[serde(default)]
    image: Option<ImageRefJson>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    image_digest: Option<String>,
}

#[derive(Deserialize)]
struct ImageRefJson {
    image: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OstreeJson {
    #[serde(default)]
    checksum: Option<String>,
}

fn entry(slot: Slot, e: EntryJson) -> Deployment {
    let (image, version, timestamp, digest) = match e.image {
        Some(i) => (i.image.map(|r| r.image), i.version, i.timestamp, i.image_digest),
        None => (None, None, None, None),
    };
    Deployment {
        slot,
        image,
        version,
        timestamp,
        digest,
        checksum: e.ostree.and_then(|o| o.checksum),
        pinned: e.pinned,
    }
}

/// Parses `bootc status --format=json`. An error if the host is not a bootc host.
pub fn parse_bootc_status(json: &str) -> Result<BootcStatus, String> {
    let host: HostJson =
        serde_json::from_str(json).map_err(|e| format!("unexpected bootc status output: {e}"))?;
    let status = host.status.ok_or("bootc reported no status")?;
    if status.booted.is_none() {
        return Err("this system is not a bootc system".to_string());
    }
    let mut deployments = Vec::new();
    if let Some(e) = status.staged {
        deployments.push(entry(Slot::Staged, e));
    }
    if let Some(e) = status.booted {
        deployments.push(entry(Slot::Booted, e));
    }
    if let Some(e) = status.rollback {
        deployments.push(entry(Slot::Rollback, e));
    }
    deployments.extend(status.other_deployments.into_iter().map(|e| entry(Slot::Other, e)));
    Ok(BootcStatus {
        deployments,
        rollback_queued: status.rollback_queued,
    })
}

#[derive(Deserialize)]
struct RpmOstreeJson {
    #[serde(default)]
    deployments: Vec<RpmDeploymentJson>,
}

#[derive(Deserialize)]
struct RpmDeploymentJson {
    #[serde(default)]
    booted: bool,
    #[serde(default)]
    staged: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    timestamp: Option<i64>,
    #[serde(default)]
    checksum: Option<String>,
    #[serde(default, rename = "container-image-reference")]
    image: Option<String>,
    #[serde(default, rename = "container-image-reference-digest")]
    digest: Option<String>,
}

/// Strips rpm-ostree's transport prefix (`ostree-image-signed:docker://`).
fn clean_image_ref(r: String) -> String {
    match r.rsplit_once("://") {
        Some((_, rest)) => rest.to_string(),
        None => r,
    }
}

/// Parses `rpm-ostree status --json`. The list is in boot order: the first non-staged
/// entry is the default boot entry, so a rollback is queued when that is not the booted one.
pub fn parse_rpm_ostree_status(json: &str) -> Result<BootcStatus, String> {
    let parsed: RpmOstreeJson =
        serde_json::from_str(json).map_err(|e| format!("unexpected rpm-ostree output: {e}"))?;
    if !parsed.deployments.iter().any(|d| d.booted) {
        return Err("rpm-ostree reported no booted deployment".to_string());
    }
    let rollback_queued = parsed
        .deployments
        .iter()
        .find(|d| !d.staged)
        .map(|d| !d.booted)
        .unwrap_or(false);
    let mut rollback_taken = false;
    let mut out: Vec<Deployment> = parsed
        .deployments
        .into_iter()
        .map(|d| {
            let slot = if d.staged {
                Slot::Staged
            } else if d.booted {
                Slot::Booted
            } else if !rollback_taken {
                rollback_taken = true;
                Slot::Rollback
            } else {
                Slot::Other
            };
            Deployment {
                slot,
                image: d.image.map(clean_image_ref),
                version: d.version,
                timestamp: d.timestamp.and_then(crate::format::unix_to_rfc3339),
                digest: d.digest,
                checksum: d.checksum,
                pinned: d.pinned,
            }
        })
        .collect();
    let rank = |s: Slot| match s {
        Slot::Staged => 0,
        Slot::Booted => 1,
        Slot::Rollback => 2,
        Slot::Other => 3,
    };
    out.sort_by_key(|d| rank(d.slot));
    Ok(BootcStatus {
        deployments: out,
        rollback_queued,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOTC: &str = r#"{
      "apiVersion": "org.containers.bootc/v1",
      "kind": "BootcHost",
      "metadata": {"name": "host"},
      "spec": {"bootOrder": "default", "image": {"image": "ghcr.io/paralelreverse/ultima-atomic-main:latest", "transport": "registry"}},
      "status": {
        "staged": null,
        "booted": {
          "image": {
            "image": {"image": "ghcr.io/paralelreverse/ultima-atomic-main:latest", "transport": "registry", "signature": "containerPolicy"},
            "version": "45.20261218.0", "timestamp": "2026-12-18T04:00:00Z",
            "imageDigest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "architecture": "amd64", "labels": {}
          },
          "cachedUpdate": null, "incompatible": false, "pinned": false, "softRebootCapable": false,
          "downloadOnly": false, "store": "ostreeContainer",
          "ostree": {"checksum": "1111", "deploySerial": 0, "stateroot": "default"}
        },
        "rollback": {
          "image": {
            "image": {"image": "ghcr.io/paralelreverse/ultima-atomic-main:latest", "transport": "registry"},
            "version": "45.20261214.0", "timestamp": "2026-12-14T04:00:00Z",
            "imageDigest": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "architecture": "amd64"
          },
          "incompatible": false, "pinned": true,
          "ostree": {"checksum": "2222", "deploySerial": 0, "stateroot": "default"}
        },
        "otherDeployments": [],
        "rollbackQueued": false,
        "type": "bootcHost"
      }
    }"#;

    #[test]
    fn parses_bootc_host() {
        let s = parse_bootc_status(BOOTC).unwrap();
        assert_eq!(s.deployments.len(), 2);
        assert!(!s.rollback_queued);
        let booted = s.booted().unwrap();
        assert_eq!(booted.version.as_deref(), Some("45.20261218.0"));
        assert_eq!(booted.image.as_deref(), Some("ghcr.io/paralelreverse/ultima-atomic-main:latest"));
        assert_eq!(booted.short_digest().as_deref(), Some("sha256:aaaaaaaaaaaa"));
        let rb = s.rollback_target().unwrap();
        assert_eq!(rb.timestamp.as_deref(), Some("2026-12-14T04:00:00Z"));
        assert!(rb.pinned);
        assert!(s.staged().is_none());
    }

    #[test]
    fn non_bootc_host_is_an_error() {
        assert!(parse_bootc_status(r#"{"apiVersion":"x","kind":"BootcHost","status":{"booted":null}}"#).is_err());
        assert!(parse_bootc_status("{}").is_err());
        assert!(parse_bootc_status("error").is_err());
    }

    #[test]
    fn staged_and_queued() {
        let json = r#"{"status": {
            "staged": {"image": {"image": {"image": "i", "transport": "registry"}, "version": "45.3"}, "pinned": false},
            "booted": {"image": {"image": {"image": "i", "transport": "registry"}, "version": "45.2"}, "pinned": false},
            "rollback": null,
            "rollbackQueued": true
        }}"#;
        let s = parse_bootc_status(json).unwrap();
        assert!(s.rollback_queued);
        assert_eq!(s.deployments[0].slot, Slot::Staged);
        assert_eq!(s.deployments[1].slot, Slot::Booted);
        assert!(s.rollback_target().is_none());
    }

    #[test]
    fn parses_rpm_ostree() {
        let json = r#"{"deployments": [
            {"id": "a", "booted": true, "staged": false, "pinned": false, "version": "45.20261218.0",
             "timestamp": 1797242400, "checksum": "1111",
             "container-image-reference": "ostree-image-signed:docker://ghcr.io/paralelreverse/ultima-atomic-main:latest",
             "container-image-reference-digest": "sha256:aaaa"},
            {"id": "b", "booted": false, "pinned": false, "version": "45.20261214.0", "timestamp": 1797000000, "checksum": "2222"},
            {"id": "c", "booted": false, "pinned": true, "version": "45.20261201.0", "checksum": "3333"}
        ], "transaction": null}"#;
        let s = parse_rpm_ostree_status(json).unwrap();
        assert!(!s.rollback_queued);
        let booted = s.booted().unwrap();
        assert_eq!(booted.image.as_deref(), Some("ghcr.io/paralelreverse/ultima-atomic-main:latest"));
        assert_eq!(booted.timestamp.as_deref(), Some("2026-12-14T10:00:00Z"));
        assert_eq!(s.rollback_target().unwrap().version.as_deref(), Some("45.20261214.0"));
        assert_eq!(s.deployments[2].slot, Slot::Other);
        assert!(s.deployments[2].pinned);
    }

    #[test]
    fn rpm_ostree_rollback_queued_and_staged_ordering() {
        // After a rollback the old deployment is first in boot order.
        let queued = r#"{"deployments": [
            {"booted": false, "version": "45.1", "checksum": "old"},
            {"booted": true, "version": "45.2", "checksum": "new"}
        ]}"#;
        let s = parse_rpm_ostree_status(queued).unwrap();
        assert!(s.rollback_queued);
        assert_eq!(s.deployments[0].slot, Slot::Booted);
        assert_eq!(s.deployments[1].slot, Slot::Rollback);

        let staged = r#"{"deployments": [
            {"booted": false, "staged": true, "version": "45.3"},
            {"booted": true, "version": "45.2"},
            {"booted": false, "version": "45.1"}
        ]}"#;
        let s = parse_rpm_ostree_status(staged).unwrap();
        assert!(!s.rollback_queued);
        assert_eq!(s.staged().unwrap().version.as_deref(), Some("45.3"));
        assert_eq!(s.rollback_target().unwrap().version.as_deref(), Some("45.1"));
        assert!(parse_rpm_ostree_status(r#"{"deployments": []}"#).is_err());
    }

    #[test]
    fn short_digest_without_algorithm() {
        let d = Deployment {
            slot: Slot::Other,
            image: None,
            version: None,
            timestamp: None,
            digest: None,
            checksum: Some("0123456789abcdef".into()),
            pinned: false,
        };
        assert_eq!(d.short_digest().as_deref(), Some("0123456789ab"));
    }

    #[test]
    fn status_commands_are_read_only() {
        assert_eq!(status_command().display(), "bootc status --format=json --format-version=1");
        assert_eq!(rpm_ostree_status_command().display(), "rpm-ostree status --json");
    }
}
