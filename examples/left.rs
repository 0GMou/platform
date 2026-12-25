//! What an account of AWS has in the region of the labs. It only looks:
//! `cargo run --release --example left -- <folder of the data>`.

use std::path::Path;

use platform::aws::{Aws, Key, tag};
use platform::connections::Connections;
use platform::error::Result;
use platform::paths::Paths;
use platform::system::keys::Own;
use serde_json::Value;

const KINDS: [(&str, &str, &str); 10] = [
    ("DescribeInstances", "reservationSet", "instanceId"),
    ("DescribeVolumes", "volumeSet", "volumeId"),
    ("DescribeAddresses", "addressesSet", "allocationId"),
    (
        "DescribeNetworkInterfaces",
        "networkInterfaceSet",
        "networkInterfaceId",
    ),
    ("DescribeSecurityGroups", "securityGroupInfo", "groupId"),
    ("DescribeSubnets", "subnetSet", "subnetId"),
    (
        "DescribeInternetGateways",
        "internetGatewaySet",
        "internetGatewayId",
    ),
    ("DescribeRouteTables", "routeTableSet", "routeTableId"),
    ("DescribeVpcs", "vpcSet", "vpcId"),
    ("DescribeSnapshots", "snapshotSet", "snapshotId"),
];

fn main() -> Result<()> {
    let root = std::env::args().nth(1).expect("the folder of the data");
    let paths = Paths::create(Path::new(&root))?;
    let connections = Connections::new(&paths, Box::new(Own));
    let settings = connections
        .settings("cloud:aws")
        .expect("AWS is not connected");
    let key = Key {
        id: settings["id"].as_str().unwrap_or_default().into(),
        secret: connections.key("cloud:aws")?,
        session: None,
    };
    let region = settings["region"].as_str().unwrap_or_default();
    let cloud = Aws::new(key, region, None);
    for (action, list, id) in KINDS {
        // The copies that others share are not of the account.
        let own = [("Owner.1", "self")];
        let fields: &[_] = if action == "DescribeSnapshots" {
            &own
        } else {
            &[]
        };
        for found in cloud.all(action, fields, list)? {
            let inside = found["instancesSet"].as_array().cloned();
            for one in inside.unwrap_or_else(|| vec![found]) {
                show(action, &one, id);
            }
        }
    }
    println!("End of what there is in {region}.");
    Ok(())
}

fn show(action: &str, one: &Value, id: &str) {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let state = [&one["instanceState"]["name"], &one["status"], &one["state"]];
    let state = state.into_iter().map(text).find(|state| !state.is_empty());
    let own = one["isDefault"] == "true" || one["defaultForAz"] == "true";
    println!(
        "{action} {} {} {} {}{}",
        text(&one[id]),
        tag(one, "Name"),
        text(&one["instanceType"]),
        state.unwrap_or_default(),
        if own {
            " (of the account since it was made)"
        } else {
            ""
        },
    );
}
