//! What the machines of a lab share: their network and who can reach it.

use serde_json::{Value, json};

use super::{
    ANYWHERE, CARD_LINK, Cloud, DOOR, GROUP, NETWORK, OUTSIDE, PART, SPACE, id, named, text, with,
};
use crate::error::{Code, Error, Result};
use crate::labs::cloud::{self, insist, prefix};
use crate::labs::ranges::Rules;
use crate::labs::{ACCESS_PORT, AGENT_PORT};
use crate::oci::{CORE, is_occupied};

/// <https://docs.oracle.com/en-us/iaas/Content/Network/Tasks/Overview_of_VCNs_and_Subnets.htm>
pub(super) static RULES: Rules = Rules {
    // Each network admits sixteen, and one is the entrance.
    amount: 15,
    bits: 16..=30,
    // The router.
    kept: 1,
    apart: &[],
    whole: &[],
};

/// What the machines of a lab share.
pub(super) struct Space {
    pub(super) network: String,
    /// The part of the network by which they are reached.
    pub(super) part: String,
    pub(super) entrance: String,
    pub(super) outside: String,
}

impl Cloud {
    /// The network of a lab, with the part by which its machines are reached. It is made the first time.
    /// `ranges` are those of the networks that it will have.
    pub(super) fn space(&self, name: &str, ranges: &[&str]) -> Result<Space> {
        let own = format!("{}{SPACE}", prefix(name));
        let outside = format!("{own}{OUTSIDE}");
        let known = |kind, name: &str| self.known(kind, name)?.map(|one| id(&one)).transpose();
        let parts = (
            known(NETWORK, &own)?,
            known(PART, &own)?,
            known(GROUP, &own)?,
            known(GROUP, &outside)?,
        );
        if let (Some(network), Some(part), Some(entrance), Some(outside)) = parts {
            return Ok(Space {
                network,
                part,
                entrance,
                outside,
            });
        }
        self.make_space(&own, ranges)
    }

    fn make_space(&self, own: &str, ranges: &[&str]) -> Result<Space> {
        let entrance_range = RULES.of(ranges)?.entrance.to_string();
        // Without a name for it, it does not give names to the machines either.
        let body = with(named(self, own), json!({ "cidrBlocks": [entrance_range] }));
        let network = self.make(NETWORK, &body)?;
        // What comes with it lets anyone enter by SSH.
        let rules = format!("/securityLists/{}", text(&network, "defaultSecurityListId"));
        let closed = json!({ "egressSecurityRules": [], "ingressSecurityRules": [] });
        insist(|| self.oci.put(&rules, &closed), is_occupied)?;
        let vcn = json!({ "vcnId": id(&network)? });

        let body = with(named(self, own), json!({ "isEnabled": true }));
        let door = id(&self.make(DOOR, &with(body, vcn.clone()))?)?;
        let rule = json!({
            "destination": ANYWHERE,
            "destinationType": "CIDR_BLOCK",
            "networkEntityId": door,
        });
        self.route(&network, &json!([rule]))?;

        // The machines go out if they have both.
        let entrance = id(&self.make(GROUP, &with(named(self, own), vcn.clone()))?)?;
        let outside = format!("{own}{OUTSIDE}");
        let outside = id(&self.make(GROUP, &with(named(self, &outside), vcn.clone()))?)?;
        let rule = json!({
            "direction": "EGRESS",
            "protocol": "all",
            "destination": ANYWHERE,
            "destinationType": "CIDR_BLOCK",
        });
        self.add_rules(&outside, json!([rule]))?;
        // Only what says that something was too big for the way. Without it, some would never answer.
        let rule = json!({
            "direction": "INGRESS",
            "protocol": "1",
            "source": ANYWHERE,
            "sourceType": "CIDR_BLOCK",
            "icmpOptions": { "type": 3, "code": 4 },
        });
        self.add_rules(&entrance, json!([rule]))?;
        self.admit(&entrance)?;

        // The last one, so that a space that has it has everything.
        let body = with(named(self, own), json!({ "cidrBlock": entrance_range }));
        let part = id(&self.make(PART, &with(body, vcn))?)?;
        Ok(Space {
            network: id(&network)?,
            part,
            entrance,
            outside,
        })
    }

    pub(super) fn route(&self, network: &Value, rules: &Value) -> Result<()> {
        let path = format!("/routeTables/{}", text(network, "defaultRouteTableId"));
        let rules = json!({ "routeRules": rules });
        insist(|| self.oci.put(&path, &rules), is_occupied).map(drop)
    }

    pub(super) fn add_rules(&self, group: &str, rules: Value) -> Result<()> {
        let path = format!("{GROUP}/{group}/actions/addSecurityRules");
        self.post(&path, &json!({ "securityRules": rules }))
            .map(drop)
    }

    /// Lets the learner in from where they are now, and nobody else.
    pub(super) fn admit(&self, group: &str) -> Result<()> {
        let own = match self.oci.is_simulated() {
            true => cloud::SIMULATED_ADDRESS.into(),
            false => cloud::own_address()?,
        };
        let wanted = format!("{own}/32");
        let rules = format!("{GROUP}/{group}/securityRules");
        let found = self.oci.all(CORE, &rules, &[("direction", "INGRESS")])?;
        let port = |rule: &Value| rule["tcpOptions"]["destinationPortRange"]["min"].as_u64();
        let (right, wrong): (Vec<_>, Vec<_>) = found
            .iter()
            .filter(|rule| port(rule).is_some())
            .partition(|rule| rule["source"] == wanted);
        if !wrong.is_empty() {
            let wrong: Vec<_> = wrong.iter().map(|rule| &rule["id"]).collect();
            let path = format!("{GROUP}/{group}/actions/removeSecurityRules");
            self.post(&path, &json!({ "securityRuleIds": wrong }))?;
        }
        let missing = [AGENT_PORT, ACCESS_PORT].into_iter();
        let missing = missing.filter(|one| !right.iter().any(|r| port(r) == Some(u64::from(*one))));
        let missing: Vec<_> = missing
            .map(|port| {
                json!({
                    "direction": "INGRESS",
                    "protocol": "6",
                    "source": wanted,
                    "sourceType": "CIDR_BLOCK",
                    "tcpOptions": { "destinationPortRange": { "min": port, "max": port } },
                })
            })
            .collect();
        match missing.is_empty() {
            true => Ok(()),
            false => self.add_rules(group, json!(missing)),
        }
    }

    pub(super) fn add_card(&self, machine: &str, network: &str, address: &str) -> Result<()> {
        let find = |kind| {
            let found = self.known(kind, network)?;
            id(&found.ok_or_else(|| Error::new(Code::Cloud, network))?)
        };
        let body = json!({
            "instanceId": machine,
            "createVnicDetails": {
                "subnetId": find(PART)?,
                "nsgIds": [find(GROUP)?],
                "privateIp": address,
                "assignPublicIp": false,
                "displayName": network,
            },
        });
        self.make(CARD_LINK, &body).map(drop)
    }
}
