//! Only reads. Says what the account uses and which quotas apply to the part of the labs, with the
//! connection that the application has saved. It fails unless every quota is there.
//! `ROOT=<folder of the data> cargo run --example quotas`.

use platform::connections::Connections;
use platform::oci::signature::Signer;
use platform::oci::{IDENTITIES, LIMITS, Oci};
use platform::paths::{Paths, default_root};

fn main() {
    let root = std::env::var("ROOT")
        .map(Into::into)
        .ok()
        .or_else(default_root);
    let paths = Paths::create(&root.unwrap()).unwrap();
    let known = Connections::new(&paths, Box::new(platform::system::keys::Own));
    let settings = known
        .settings("cloud:oci")
        .expect("Oracle Cloud is not connected");
    let text = |name: &str| settings[name].as_str().unwrap().to_string();
    let (account, place) = (text("account"), text("place"));
    let who = format!("{account}/{}/{}", text("user"), text("fingerprint"));
    let signer = Signer::new(who, &known.key("cloud:oci").unwrap()).unwrap();
    let oci = Oci::new(signer, &text("region"), settings["endpoint"].as_str());
    let domains = oci.get(
        IDENTITIES,
        "/availabilityDomains",
        &[("compartmentId", &account)],
    );
    let domains = domains.unwrap();
    let mut wrong = Vec::new();
    for (service, name, most) in [
        ("compute", "standard-a1-core-count", 2.0),
        ("compute", "standard-a1-memory-count", 12.0),
        ("compute", "standard-a1-core-regional-count", 2.0),
        ("compute", "standard-a1-memory-regional-count", 12.0),
        ("block-storage", "total-storage-gb", 200.0),
        ("block-storage", "backup-count", 5.0),
        // These have to be zero: with them something could be paid.
        ("compute", "standard-e4-core-count", 0.0),
        ("compute", "standard-e5-core-count", 0.0),
    ] {
        let fields = [
            ("compartmentId", account.as_str()),
            ("serviceName", service),
            ("name", name),
        ];
        let found = oci.all(LIMITS, "/limitDefinitions", &fields).unwrap();
        let Some(limit) = found.iter().find(|one| one["name"] == name) else {
            println!("{name}: this account does not have it");
            if most > 0.0 {
                wrong.push(name.into());
            }
            continue;
        };
        let mut parts = vec![None];
        if limit["scopeType"] == "AD" {
            let names = domains.as_array().unwrap().iter();
            parts = names.map(|one| one["name"].as_str()).collect();
        }
        for part in parts {
            let ask = |of: &str| {
                let mut fields = vec![("compartmentId", of)];
                fields.extend(part.map(|part| ("availabilityDomain", part)));
                let path = format!("/services/{service}/limits/{name}/resourceAvailability");
                oci.get(LIMITS, &path, &fields)
            };
            let whole = ask(&account).map(|one| one["used"].clone());
            let labs = ask(&place);
            println!("{name} {part:?}: used in the account {whole:?}; labs {labs:?}");
            let quota = labs
                .ok()
                .and_then(|one| one["effectiveQuotaValue"].as_f64());
            if quota.is_none_or(|quota| quota > most || (most > 0.0 && quota < most)) {
                wrong.push(format!("{name} {part:?}: {quota:?}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "without a quota, make nothing: {wrong:#?}"
    );
}
