//! What the machines cost, asked to the cloud itself: its prices change, and each region has its own.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{Value, json};
use standard::certification::list;

use super::sizes::Size;
use crate::aws::{Aws, PRICES};
use crate::error::{Code, Error, Result};
use crate::labs::provider::{Cost, Needs};

/// With which the cloud turns what costs a month into what costs an hour.
const HOURS: f64 = 730.0;

/// Something with a price of its own: its service, how to ask for it, and how the name of its use ends.
struct Item<'a> {
    service: &'a str,
    filters: Vec<(&'a str, &'a str)>,
    usage: String,
}

fn machine(size: &str) -> Item<'_> {
    Item {
        service: "AmazonEC2",
        filters: vec![
            ("instanceType", size),
            ("operatingSystem", "Linux"),
            ("tenancy", "Shared"),
            ("preInstalledSw", "NA"),
            ("capacitystatus", "Used"),
        ],
        usage: format!("BoxUsage:{size}"),
    }
}

fn disk() -> Item<'static> {
    Item {
        service: "AmazonEC2",
        filters: vec![("productFamily", "Storage"), ("volumeApiName", "gp3")],
        usage: "EBS:VolumeUsage.gp3".into(),
    }
}

fn copy() -> Item<'static> {
    Item {
        service: "AmazonEC2",
        filters: vec![("productFamily", "Storage Snapshot")],
        usage: "EBS:SnapshotUsage".into(),
    }
}

fn address() -> Item<'static> {
    Item {
        service: "AmazonVPC",
        filters: vec![("group", "VPCPublicIPv4Address")],
        usage: "PublicIPv4:InUseAddress".into(),
    }
}

/// Those that are already known in each region, while the application is open.
#[derive(Default)]
pub struct Prices(Mutex<BTreeMap<(String, String), f64>>);

impl Prices {
    /// `least` says the smallest disk that an image admits.
    pub fn of(
        &self,
        cloud: &Aws,
        machines: &[Needs],
        least: impl Fn(&str) -> Result<u64>,
    ) -> Result<Cost> {
        let disk = self.price(cloud, &disk())?;
        let address = self.price(cloud, &address())?;
        let mut cost = Cost {
            on_hour: 0.0,
            off_month: 0.0,
            copy_month: self.price(cloud, &copy())?,
        };
        for needs in machines {
            let size = Size::for_needs(needs)?;
            let gib = needs.disk_gib.max(least(needs.image)?);
            let gib = gib + needs.extra_disks_gib.iter().sum::<u64>();
            cost.off_month += disk * gib as f64;
            cost.on_hour += self.price(cloud, &machine(size.name))? + address;
        }
        cost.on_hour += cost.off_month / HOURS;
        Ok(cost)
    }

    fn price(&self, cloud: &Aws, item: &Item) -> Result<f64> {
        let place = (cloud.region.clone(), item.usage.clone());
        let known = || self.0.lock().unwrap_or_else(|broken| broken.into_inner());
        if let Some(price) = known().get(&place) {
            return Ok(*price);
        }
        let filters = [("regionCode", cloud.region.as_str())];
        let filters = filters.iter().chain(&item.filters);
        let filters: Vec<_> = filters
            .map(|(field, value)| json!({ "Type": "TERM_MATCH", "Field": field, "Value": value }))
            .collect();
        let question =
            json!({ "ServiceCode": item.service, "FormatVersion": "aws_v1", "Filters": filters });
        let answer = cloud.tell(PRICES, "GetProducts", &question)?;
        let price = read(&answer, &item.usage);
        let price = price.ok_or_else(|| Error::new(Code::Cloud, &item.usage))?;
        known().insert(place, price);
        Ok(price)
    }
}

/// Finds a price in what the cloud answers. The name of each use has the region before it.
fn read(answer: &Value, usage: &str) -> Option<f64> {
    let products = list(&answer["PriceList"]).iter().map(crate::aws::inside);
    let is_wanted = |product: &Value| {
        let known = product["product"]["attributes"]["usagetype"].as_str();
        let before = known.and_then(|known| known.strip_suffix(usage));
        before.is_some_and(|before| before.is_empty() || before.ends_with('-'))
    };
    let product = products.into_iter().find(is_wanted)?;
    let offer = product["terms"]["OnDemand"].as_object()?.values().next()?;
    // What the first units cost can be less, and it is never said that something costs less than it does.
    let prices = offer["priceDimensions"].as_object()?.values();
    let prices = prices.filter_map(|price| price["pricePerUnit"]["USD"].as_str()?.parse().ok());
    prices.reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the public list of prices of Amazon had them for Ireland in December of 2026.
    fn answer(uses: &[(&str, &str)]) -> Value {
        let products = uses.iter().map(|(usage, price)| {
            let product = json!({
                "product": { "attributes": { "usagetype": usage } },
                "terms": { "OnDemand": { "A.B": { "priceDimensions": { "A.B.C": {
                    "beginRange": "0", "endRange": "Inf", "pricePerUnit": { "USD": price },
                } } } } },
            });
            product.to_string()
        });
        json!({ "PriceList": products.collect::<Vec<_>>() })
    }

    #[test]
    fn each_use_has_its_price() {
        let disks = answer(&[
            ("EU-EBS:VolumeUsage.MULTI_AZ_1.gp3", "0.1760000000"),
            ("EU-EBS:VolumeUsage.gp3", "0.0880000000"),
        ]);
        assert_eq!(read(&disks, &disk().usage), Some(0.088));
        let machines = answer(&[
            ("EU-HostBoxUsage:t3.nano", "0.0000000000"),
            ("EU-UnusedBox:t3.nano", "0.0057000000"),
            ("EU-BoxUsage:t3.nano", "0.0057000000"),
        ]);
        assert_eq!(read(&machines, &machine("t3.nano").usage), Some(0.0057));
        let addresses = answer(&[
            ("PublicIPv4:IdleAddress", "0.0010000000"),
            ("PublicIPv4:InUseAddress", "0.0050000000"),
        ]);
        assert_eq!(read(&addresses, &address().usage), Some(0.005));
        // Something unknown is not free.
        assert_eq!(read(&addresses, &copy().usage), None);
        assert_eq!(read(&json!({}), &copy().usage), None);
    }
}
