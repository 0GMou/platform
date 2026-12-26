//! How the learner gives access to the labs in their account of Oracle: the text prepares a part of it only
//! for them.

use std::sync::OnceLock;

use serde_json::Value;
use standard::certification::list;

use super::{Cloud, MACHINE, free, text};
use crate::error::{Code, Error, Result};
use crate::labs::access::{Access, insist};
use crate::oci::signature::Signer;
use crate::oci::{IDENTITIES, Oci};
use crate::system::keys::Secret;

static ACCESS: Access = Access::new(include_str!("../../../guest/oci.sh"));

/// The texts to paste: one prepares the account, and the other one leaves it as it was.
pub fn scripts() -> Result<Value> {
    let all = free::ALL;
    ACCESS.scripts(&[
        ("@processors@", all.processors.to_string()),
        ("@memory@", all.memory_gib.to_string()),
        ("@disk@", all.disk_gib.to_string()),
        ("@copies@", all.copies.to_string()),
    ])
}

/// Enters with what the text has answered, and returns what to keep.
pub fn try_settings(written: &Value) -> Result<(Value, Secret)> {
    let names = ["account", "user", "fingerprint", "region", "place"];
    ACCESS.enter(written, &names, |settings, secret| {
        let cloud = enter(&settings, &secret)?;
        let recent = [Code::NoCloudAccess, Code::NoCloudPermission, Code::NoQuota];
        insist(&recent, || try_cloud(&cloud))?;
        Ok((settings, secret))
    })
}

/// Everything that the labs will need to look at.
fn try_cloud(cloud: &Cloud) -> Result<()> {
    check(cloud)?;
    free::check_quotas(cloud)?;
    free::everything(cloud).map(drop)
}

/// Whether the key works, and in the right place.
pub fn check(cloud: &Cloud) -> Result<()> {
    let path = format!("/tenancies/{}/regionSubscriptions", cloud.account);
    let regions = cloud.oci.get(IDENTITIES, &path, &[])?;
    let mut regions = list(&regions).iter();
    // Only what is there is free.
    if !regions.any(|one| one["isHomeRegion"] == true && one["regionName"] == cloud.oci.region) {
        return Err(Error::new(Code::Cloud, &cloud.oci.region));
    }
    cloud.all(MACHINE, "").map(drop)
}

pub fn enter(settings: &Value, secret: &Secret) -> Result<Cloud> {
    let [account, user, fingerprint] =
        ["account", "user", "fingerprint"].map(|name| text(settings, name));
    let signer = Signer::new(format!("{account}/{user}/{fingerprint}"), secret)?;
    let endpoint = settings["endpoint"].as_str();
    Ok(Cloud {
        oci: Oci::new(signer, text(settings, "region"), endpoint),
        account: account.into(),
        place: text(settings, "place").into(),
        domains: OnceLock::new(),
        limits: free::Limits::default(),
    })
}
