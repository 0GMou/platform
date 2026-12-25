//! What the machines of the labs in AWS say in their screen, and who can enter in them. It only looks:
//! `cargo run --example console -- <folder of the data>`.

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use platform::aws::{Aws, Key, tag};
use platform::connections::Connections;
use platform::error::Result;
use platform::paths::Paths;
use platform::system::keys::Own;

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
    let cloud = Aws::new(key, settings["region"].as_str().unwrap_or_default(), None);
    for group in cloud.all("DescribeSecurityGroups", &[], "securityGroupInfo")? {
        println!(
            "group {}: in {}",
            tag(&group, "Name"),
            group["ipPermissions"]
        );
    }
    for table in cloud.all("DescribeRouteTables", &[], "routeTableSet")? {
        println!(
            "routes of {}: {}; {}",
            table["vpcId"], table["routeSet"], table["associationSet"]
        );
    }
    for address in cloud.all("DescribeAddresses", &[], "addressesSet")? {
        println!("address {address}");
    }
    for found in cloud.all("DescribeInstances", &[], "reservationSet")? {
        for machine in found["instancesSet"].as_array().into_iter().flatten() {
            let id = machine["instanceId"].as_str().unwrap_or_default();
            println!(
                "machine {id} {}: {}",
                machine["instanceState"]["name"], machine["networkInterfaceSet"]
            );
            let status = cloud.machines("DescribeInstanceStatus", &[("InstanceId.1", id)]);
            println!(
                "status: {:?}",
                status.map(|found| found["instanceStatusSet"].to_string())
            );
            let said = cloud.machines(
                "GetConsoleOutput",
                &[("InstanceId", id), ("Latest", "true")],
            );
            match said {
                Ok(said) => {
                    let packed: String = said["output"]
                        .as_str()
                        .unwrap_or_default()
                        .split_whitespace()
                        .collect();
                    let text = STANDARD.decode(packed).unwrap_or_default();
                    println!("{}", String::from_utf8_lossy(&text));
                }
                Err(error) => println!("it does not say it: {error}"),
            }
        }
    }
    Ok(())
}
