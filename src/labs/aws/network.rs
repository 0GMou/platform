//! What the machines of a lab share: their network, their addresses and who can reach them.

use std::io::ErrorKind;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use standard::certification::list;

use super::requests::{id, pairs, seen, tags};
use super::{ADDRESSES, Amazon, GROUP, Machine, NETWORK, OUTSIDE, PART, SPACE, sizes};
use crate::aws::{Aws, gone, is_missing};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{self, insist, prefix, until};
use crate::labs::ranges::{PRIVATE, Range, Rules};
use crate::labs::{ACCESS_PORT, AGENT_PORT};
use crate::paths::{read, write_whole};

/// <https://docs.aws.amazon.com/vpc/latest/userguide/vpc-cidr-blocks.html>
pub(super) static RULES: Rules = Rules {
    // An account can add five to each network unless it asks for more, and one is the entrance.
    amount: 4,
    bits: 16..=28,
    // The router, the names and one for later.
    kept: 3,
    apart: &[
        PRIVATE[0],
        PRIVATE[1],
        PRIVATE[2],
        Range::new([198, 19, 0, 0], 16),
    ],
    whole: &[
        Range::new([10, 0, 0, 0], 16),
        Range::new([172, 31, 0, 0], 16),
    ],
};

/// What the machines of a lab share.
#[derive(Serialize, Deserialize)]
pub(super) struct Space {
    pub(super) network: String,
    /// The part of the network by which they are reached.
    pub(super) part: String,
    pub(super) entrance: String,
    pub(super) outside: String,
}

pub(super) fn make_part(
    cloud: &Aws,
    name: &str,
    network: &str,
    range: &str,
    zone: &str,
) -> Result<String> {
    let tags = tags("subnet", name);
    let mut fields = vec![
        ("VpcId", network),
        ("CidrBlock", range),
        ("AvailabilityZone", zone),
    ];
    fields.extend(pairs(&tags));
    id(&cloud.machines("CreateSubnet", &fields)?["subnet"]["subnetId"])
}

pub(super) fn make_group(cloud: &Aws, name: &str, network: &str) -> Result<String> {
    let tags = tags("security-group", name);
    let mut fields = vec![
        ("VpcId", network),
        ("GroupName", name),
        ("GroupDescription", name),
    ];
    fields.extend(pairs(&tags));
    id(&cloud.machines("CreateSecurityGroup", &fields)?["groupId"])
}

/// Takes away the rule with which every new group lets everything out.
pub(super) fn close(cloud: &Aws, group: &str) -> Result<()> {
    let fields = [
        ("GroupId", group),
        ("IpPermissions.1.IpProtocol", "-1"),
        ("IpPermissions.1.IpRanges.1.CidrIp", "0.0.0.0/0"),
    ];
    cloud
        .machines("RevokeSecurityGroupEgress", &fields)
        .map(drop)
}

impl Amazon {
    /// The network of a lab, with the part by which its machines are reached. It is made the first time.
    /// `ranges` are those of the networks that it will have.
    pub(super) fn space(&self, cloud: &Aws, name: &str, ranges: &[&str]) -> Result<Space> {
        // If the cloud does not show it yet, another one would be made.
        let file = self.space_file(name)?;
        match read(&file) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            kept => return Ok(serde_json::from_slice(&kept?)?),
        }
        let space = self.find_space(cloud, name, ranges)?;
        write_whole(&file, json!(space).to_string().as_bytes())?;
        Ok(space)
    }

    /// Where what the machines of a lab share is written down.
    pub(super) fn space_file(&self, name: &str) -> Result<PathBuf> {
        let file = format!("{}{SPACE}.json", prefix(name));
        Ok(self.way.folder_of(name)?.join(file))
    }

    fn find_space(&self, cloud: &Aws, name: &str, ranges: &[&str]) -> Result<Space> {
        let own = format!("{}{SPACE}", prefix(name));
        let outside = format!("{own}{OUTSIDE}");
        let parts = (
            Self::known(cloud, &NETWORK, &own)?,
            Self::known(cloud, &PART, &own)?,
            Self::known(cloud, &GROUP, &own)?,
            Self::known(cloud, &GROUP, &outside)?,
        );
        if let (Some(network), Some(part), Some(entrance), Some(outside)) = parts {
            return Ok(Space {
                network,
                part,
                entrance,
                outside,
            });
        }
        self.make_space(cloud, &own, ranges)
    }

    fn make_space(&self, cloud: &Aws, own: &str, ranges: &[&str]) -> Result<Space> {
        let beginning = RULES.of(ranges)?;
        let range = beginning.range.to_string();
        let mut fields = vec![("CidrBlock", range.as_str())];
        let tags = tags("vpc", own);
        fields.extend(pairs(&tags));
        let network = cloud.machines("CreateVpc", &fields)?;
        let network = id(&network["vpc"]["vpcId"])?;
        until(|| {
            let found = cloud.machines("DescribeVpcs", &[("VpcId.1", &network)]);
            Ok(match found {
                Ok(found) if found["vpcSet"][0]["state"] == "available" => Ok(()),
                Err(error) if !is_missing(&error) => return Err(error),
                _ => Err(network.clone()),
            })
        })?;
        // Not even the names lead outside.
        let fields = [
            ("VpcId", network.as_str()),
            ("EnableDnsSupport.Value", "false"),
        ];
        cloud.machines("ModifyVpcAttribute", &fields)?;

        let tags = self::tags("internet-gateway", own);
        let door = cloud.machines("CreateInternetGateway", &pairs(&tags))?;
        let door = id(&door["internetGateway"]["internetGatewayId"])?;
        let fields = [("InternetGatewayId", door.as_str()), ("VpcId", &network)];
        cloud.machines("AttachInternetGateway", &fields)?;
        let fields = [("Filter.1.Name", "vpc-id"), ("Filter.1.Value.1", &network)];
        let way = seen(|| {
            let ways = cloud.machines("DescribeRouteTables", &fields)?;
            id(&ways["routeTableSet"][0]["routeTableId"])
        })?;
        let fields = [
            ("RouteTableId", way.as_str()),
            ("DestinationCidrBlock", "0.0.0.0/0"),
            ("GatewayId", &door),
        ];
        cloud.machines("CreateRoute", &fields)?;

        let zone = Self::zone(cloud)?;
        Self::add_range(cloud, &network, beginning.entrance)?;
        let entrance_range = beginning.entrance.to_string();
        let part = make_part(cloud, own, &network, &entrance_range, &zone)?;
        let entrance = make_group(cloud, own, &network)?;
        close(cloud, &entrance)?;
        // Those that go to the internet also have this one, which lets everything out.
        let outside = make_group(cloud, &format!("{own}{OUTSIDE}"), &network)?;
        let space = Space {
            network,
            part,
            entrance,
            outside,
        };
        Self::admit(cloud, &space.entrance)?;
        Ok(space)
    }

    /// Gives some addresses to a network of the account, unless they are already among its own.
    pub(super) fn add_range(cloud: &Aws, network: &str, range: Range) -> Result<()> {
        let has_them = || -> Result<bool> {
            let found = seen(|| cloud.machines("DescribeVpcs", &[("VpcId.1", network)]))?;
            let found = &found["vpcSet"][0];
            let is_there = |own: &Value| own["cidrBlockState"]["state"] == "associated";
            let added = list(&found["cidrBlockAssociationSet"]).iter();
            let added = added.filter(|own| is_there(own));
            let mut own = std::iter::once(found).chain(added);
            Ok(own.any(|own| {
                let own = own["cidrBlock"].as_str().and_then(Range::parse);
                own.is_some_and(|own| own.has(range))
            }))
        };
        if has_them()? {
            return Ok(());
        }
        let range = range.to_string();
        let fields = [("VpcId", network), ("CidrBlock", &range)];
        cloud.machines("AssociateVpcCidrBlock", &fields)?;
        until(|| {
            Ok(match has_them()? {
                true => Ok(()),
                false => Err(range.clone()),
            })
        })
    }

    /// A part of the region that has the machines that are used.
    pub(super) fn zone(cloud: &Aws) -> Result<String> {
        let fields = [
            ("LocationType", "availability-zone"),
            ("Filter.1.Name", "instance-type"),
            ("Filter.1.Value.1", sizes::ALL[0].name),
        ];
        let found = cloud.all(
            "DescribeInstanceTypeOfferings",
            &fields,
            "instanceTypeOfferingSet",
        )?;
        let mut zones: Vec<_> = found
            .iter()
            .filter_map(|one| one["location"].as_str())
            .collect();
        zones.sort_unstable();
        let first = zones
            .first()
            .ok_or_else(|| Error::new(Code::Cloud, sizes::ALL[0].name))?;
        Ok((*first).to_string())
    }

    /// Lets the learner in from where they are now, and nobody else.
    pub(super) fn admit(cloud: &Aws, group: &str) -> Result<()> {
        let wanted = format!("{}/32", Self::own_address(cloud)?);
        let found = seen(|| cloud.machines("DescribeSecurityGroups", &[("GroupId.1", group)]))?;
        let rules = list(&found["securityGroupInfo"][0]["ipPermissions"]);
        let ranges = rules.iter().flat_map(|rule| {
            let port = rule["fromPort"].as_str().unwrap_or_default();
            let ranges = list(&rule["ipRanges"]).iter();
            ranges.map(move |range| (port, range["cidrIp"].as_str().unwrap_or_default()))
        });
        let known: Vec<_> = ranges.collect();
        let ports = [AGENT_PORT.to_string(), ACCESS_PORT.to_string()];
        let rule = |port: &str, range: &str| {
            [
                ("GroupId".to_string(), group.to_string()),
                ("IpPermissions.1.IpProtocol".into(), "tcp".into()),
                ("IpPermissions.1.FromPort".into(), port.to_string()),
                ("IpPermissions.1.ToPort".into(), port.to_string()),
                (
                    "IpPermissions.1.IpRanges.1.CidrIp".into(),
                    range.to_string(),
                ),
            ]
        };
        for (port, range) in &known {
            if *range != wanted {
                gone(cloud.machines("RevokeSecurityGroupIngress", &pairs(&rule(port, range))))?;
            }
        }
        for port in &ports {
            if !known.contains(&(port, &wanted)) {
                let fields = rule(port, &wanted);
                match cloud.machines("AuthorizeSecurityGroupIngress", &pairs(&fields)) {
                    // It was not shown yet.
                    Err(error) if error.detail.contains("InvalidPermission.Duplicate") => {}
                    result => drop(result?),
                }
            }
        }
        Ok(())
    }

    fn own_address(cloud: &Aws) -> Result<String> {
        match cloud.is_simulated() {
            true => Ok(cloud::SIMULATED_ADDRESS.into()),
            false => cloud::own_address(),
        }
    }

    /// The learner can have moved to another place, or have received another address.
    pub(super) fn admit_again(&self, name: &str) -> Result<()> {
        let cloud = self.cloud()?;
        match Self::known(&cloud, &GROUP, &format!("{}{SPACE}", prefix(name)))? {
            Some(group) => Self::admit(&cloud, &group),
            None => Ok(()),
        }
    }

    /// Gives a machine an address in which the learner can reach it, and writes it down.
    pub(super) fn give_address(&self, cloud: &Aws, machine: &Machine) -> Result<()> {
        let entrance = machine.entrance.as_deref();
        let entrance = entrance.ok_or_else(|| Error::new(Code::Cloud, &machine.name))?;
        let write = |address: &str| self.way.write_address(&machine.name, address);
        if let Some(address) = &machine.address {
            return write(address);
        }
        let (given, address) = Self::take_address(cloud, &machine.name)?;
        // A machine that already has it is not given one again, so nothing else would write it down.
        write(&address)?;
        let fields = [
            ("AllocationId", given.as_str()),
            ("NetworkInterfaceId", entrance),
        ];
        // The cloud can still say how it was before it was asked to turn on.
        let is_turning_on = |error: &Error| error.detail.contains("IncorrectInstanceState");
        insist(
            || cloud.machines("AssociateAddress", &fields).map(drop),
            is_turning_on,
        )
    }

    /// An address for a machine. One that was asked for and never used is not paid twice.
    fn take_address(cloud: &Aws, name: &str) -> Result<(String, String)> {
        let of = |found: &Value| Ok((id(&found["allocationId"])?, id(&found["publicIp"])?));
        let fields = [("Filter.1.Name", "tag:Name"), ("Filter.1.Value.1", name)];
        let known = cloud.all(ADDRESSES.look, &fields, ADDRESSES.list)?;
        if let Some(known) = known.first() {
            return of(known);
        }
        let tags = tags("elastic-ip", name);
        let mut fields = vec![("Domain", "vpc")];
        fields.extend(pairs(&tags));
        of(&cloud.machines("AllocateAddress", &fields)?)
    }

    pub(super) fn release_addresses(
        cloud: &Aws,
        name: &str,
        is_wanted: impl Fn(&str) -> bool,
    ) -> Result<()> {
        for (id, name) in Self::named(cloud, &ADDRESSES, name)? {
            if !is_wanted(&name) {
                continue;
            }
            let found = cloud.machines("DescribeAddresses", &[("AllocationId.1", &id)]);
            let found = match found {
                Err(error) if is_missing(&error) => continue,
                found => found?,
            };
            if let Some(association) = found["addressesSet"][0]["associationId"].as_str() {
                let fields = [("AssociationId", association)];
                gone(cloud.machines("DisassociateAddress", &fields))?;
            }
            gone(cloud.machines("ReleaseAddress", &[("AllocationId", &id)]))?;
        }
        Ok(())
    }
}
