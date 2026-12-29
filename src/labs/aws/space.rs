//! The labs that happen in the account itself, without machines. The learner makes things with a key
//! that only knows how to make those of the lab, and the application finds them, looks at them and
//! deletes them.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::{Duration, Instant};

use codes::{encode, hexadecimal};
use serde_json::{Value, json};
use standard::certification::{list, strings};

use super::roles::{self, Roles};
use super::{Amazon, KINDS, NAME, NETWORK};
use crate::aws::{Aws, IDENTITIES, Key, RESOURCES, SESSIONS, TYPES, gone, inside, is_missing, tag};
use crate::client::{self, Trust};
use crate::error::{Code, Error, Result};
use crate::labs::account::{Name, gives_keys, manages_keys};
use crate::labs::lab::mark;
use crate::labs::provider::{Account, Entry, Resource};
use crate::paths::random_bytes;
use crate::system::keys::Secret;

const ROLE: &str = "space";
const POLICY: &str = "lab";
const PAUSE: Duration = Duration::from_secs(3);
/// Some things take several minutes to be made or deleted.
const REQUEST_LIMIT: Duration = Duration::from_secs(20 * 60);
/// What is deleted can need that something else is deleted before.
const DELETE_LIMIT: Duration = Duration::from_secs(20 * 60);
/// A new key takes a while to be known everywhere.
const ROLE_LIMIT: Duration = Duration::from_secs(90);
/// Between the first service that knows it and the last one.
const SPREAD: Duration = Duration::from_secs(5);
/// Start of the kinds of things among which are those of the machines of the labs.
const NETWORKS: &str = "AWS::EC2::";
const PORTAL: &str = "https://signin.aws.amazon.com/federation";

fn role(prefix: &str) -> String {
    format!("{prefix}{ROLE}")
}

/// Names of the keys of the labs that begin like this. If the key of the learner cannot see them, it has
/// not made any.
pub(super) fn keys(cloud: &Aws, prefix: &str) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut next: Option<String> = None;
    loop {
        let fields = next.iter().map(|next| ("Marker", next.as_str()));
        let answer = match cloud.ask(IDENTITIES, "ListRoles", &fields.collect::<Vec<_>>()) {
            Err(error) if error.code == Code::NoCloudPermission => return Ok(found),
            answer => answer?,
        };
        let answer = &answer["ListRolesResult"];
        let names = list(&answer["Roles"]).iter();
        let names = names.filter_map(|role| role["RoleName"].as_str());
        found.extend(
            names
                .filter(|name| name.starts_with(prefix) && name.ends_with(ROLE))
                .map(str::to_string),
        );
        next = answer["Marker"].as_str().map(str::to_string);
        if next.is_none() {
            return Ok(found);
        }
    }
}

/// What the application has made in the networks of the cloud, with what the cloud adds to each network.
fn made_here(cloud: &Aws) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    for machine in cloud.all("DescribeInstances", &[], "reservationSet")? {
        let machines = list(&machine["instancesSet"]).iter();
        let own = machines.filter(|machine| tag(machine, "Name").starts_with(&mark()));
        found.extend(own.filter_map(|own| Some(own["instanceId"].as_str()?.to_string())));
    }
    for kind in KINDS {
        let own = Amazon::named(cloud, &kind, &mark())?.into_iter();
        found.extend(own.map(|(id, _)| id));
    }
    for (network, _) in Amazon::named(cloud, &NETWORK, &mark())? {
        let fields = [("Filter.1.Name", "vpc-id"), ("Filter.1.Value.1", &network)];
        for (action, items, id) in [
            ("DescribeSecurityGroups", "securityGroupInfo", "groupId"),
            ("DescribeRouteTables", "routeTableSet", "routeTableId"),
            ("DescribeNetworkAcls", "networkAclSet", "networkAclId"),
        ] {
            let inside = cloud.all(action, &fields, items)?.into_iter();
            found.extend(inside.filter_map(|one| Some(one[id].as_str()?.to_string())));
        }
    }
    Ok(found)
}

/// What the cloud says about some kinds of things.
struct Needs {
    /// What has to be done to manage them.
    permissions: BTreeSet<String>,
    /// How each kind can have a role.
    roles: BTreeMap<String, Roles>,
}

/// With one of these, the key of a lab could do more than what it is for, or could not make it.
fn is_refused(kind: &str) -> bool {
    manages_keys(kind) || roles::runs_in_others(kind) || roles::has_always_one(kind)
}

fn needs(cloud: &Aws, kinds: &[String]) -> Result<Needs> {
    let mut needs = Needs {
        permissions: BTreeSet::new(),
        roles: BTreeMap::new(),
    };
    if let Some(kind) = kinds.iter().find(|kind| is_refused(kind)) {
        return Err(Error::new(Code::RefusedKind, kind));
    }
    for kind in kinds {
        let fields = [("Type", "RESOURCE"), ("TypeName", kind.as_str())];
        let found = cloud.ask(TYPES, "DescribeType", &fields)?;
        let schema = inside(&found["DescribeTypeResult"]["Schema"]);
        let handlers = &schema["handlers"];
        let needs_parent = !handlers["list"]["handlerSchema"]["required"].is_null();
        if roles::is_required(&schema) {
            return Err(Error::new(Code::RefusedKind, kind));
        }
        // Nobody could delete it.
        if handlers["list"].is_null() || handlers["delete"].is_null() || needs_parent {
            return Err(Error::new(Code::NotSupported, kind));
        }
        for (_, handler) in handlers.as_object().into_iter().flatten() {
            let permissions = strings(&handler["permissions"]).map(str::to_string);
            needs.permissions.extend(permissions);
        }
        needs.roles.insert(kind.clone(), roles::of(&schema));
    }
    // With these, the key of the lab could give itself all the others.
    let is_own = |permission: &String| {
        let service = permission.split(':').next().unwrap_or_default();
        service != "*" && !gives_keys(service) && !roles::is_order(permission)
    };
    needs.permissions.retain(is_own);
    Ok(needs)
}

/// All the properties of something, if it still exists. The list does not say everything about each one.
fn whole(cloud: &Aws, kind: &str, id: &str) -> Result<Option<Value>> {
    let asked = json!({ "TypeName": kind, "Identifier": id });
    match cloud.tell(RESOURCES, "GetResource", &asked) {
        Err(error) if is_missing(&error) => Ok(None),
        answer => Ok(Some(inside(&answer?["ResourceDescription"]["Properties"]))),
    }
}

/// Changes only in the region of the labs, and looking at whatever the console needs to show it.
fn policy(permissions: &BTreeSet<String>, region: &str) -> Value {
    let service = |permission: &String| permission.split(':').next().map(str::to_string);
    let services: BTreeSet<_> = permissions.iter().filter_map(service).collect();
    let looks = services.iter().flat_map(|service| {
        ["Describe*", "Get*", "List*"].map(|action| format!("{service}:{action}"))
    });
    // The way in which the application makes what the certification prepares.
    let makes = [
        "cloudformation:CreateResource",
        "cloudformation:GetResourceRequestStatus",
    ];
    let changes = permissions.iter().map(String::as_str).chain(makes);
    json!({ "Version": "2012-10-17", "Statement": [
        { "Effect": "Allow", "Action": looks.collect::<Vec<_>>(), "Resource": "*" },
        { "Effect": "Allow", "Action": changes.collect::<Vec<_>>(), "Resource": "*",
          "Condition": { "StringEquals": { "aws:RequestedRegion": region } } },
    ] })
}

/// How it is called in the lab: by its name, that the cloud keeps in several places.
fn has_name(resource: &Resource, name: &str) -> bool {
    let properties = resource.properties.as_object().into_iter().flatten();
    let mut names = properties.filter(|(key, _)| key.ends_with("Name"));
    let mut tags = list(&resource.properties["Tags"]).iter();
    resource.id == name
        || names.any(|(_, value)| value == name)
        || tags.any(|tag| tag["Key"] == "Name" && tag["Value"] == name)
}

/// The properties with which something is made, with its name in one of those places.
fn named(properties: &Value, name: &str) -> Value {
    let mut whole = Resource {
        kind: String::new(),
        id: String::new(),
        properties: match properties.is_object() {
            true => properties.clone(),
            false => json!({}),
        },
    };
    if !has_name(&whole, name) {
        let mut tags = list(&whole.properties["Tags"]).to_vec();
        tags.push(json!({ "Key": "Name", "Value": name }));
        whole.properties["Tags"] = json!(tags);
    }
    whole.properties
}

/// Makes something with a key that can be new. The answer is the last that is known of it.
fn create(cloud: &Aws, kind: &str, wanted: &Value) -> Result<Value> {
    let wanted = wanted.to_string();
    when_known(|| {
        // If it has to be asked again because the answer did not arrive, it is the same thing.
        let once = hexadecimal(&random_bytes::<16>());
        let asked = json!({ "TypeName": kind, "DesiredState": wanted, "ClientToken": once });
        let mut answer = cloud.tell(RESOURCES, "CreateResource", &asked)?;
        let event = finish(cloud, answer["ProgressEvent"].take())?;
        // It can also be known once it has been admitted.
        match event["ErrorCode"] == "AccessDenied" {
            true => Err(Error::new(Code::NoCloudPermission, kind)),
            false => Ok(event),
        }
    })
}

/// The deletion of something that has already been asked for.
struct Deletion {
    event: Value,
    start: Instant,
}

/// Asks for the deletion of something, or looks at how the one asked for goes. The answer is whether it
/// is gone.
fn delete(cloud: &Aws, resource: &Resource, asked: &mut Option<Deletion>) -> Result<bool> {
    let (event, start) = match asked.take() {
        Some(deletion) => (progress(cloud, &deletion.event)?, deletion.start),
        None => {
            let asked = json!({ "TypeName": resource.kind, "Identifier": resource.id });
            match cloud.tell(RESOURCES, "DeleteResource", &asked) {
                Err(error) if is_missing(&error) => return Ok(true),
                answer => (answer?["ProgressEvent"].take(), Instant::now()),
            }
        }
    };
    if is_running(&event) && start.elapsed() <= REQUEST_LIMIT {
        *asked = Some(Deletion { event, start });
        return Ok(false);
    }
    let is_gone = event["OperationStatus"] == "SUCCESS"
        || event["ErrorCode"] == "NotFound"
        // Some kinds do not say it so.
        || matches!(whole(cloud, &resource.kind, &resource.id), Ok(None));
    match is_gone {
        true => Ok(true),
        false => Err(failure(&event, &resource.kind, &resource.id)),
    }
}

/// Goes on with all of them at once until each one is done. One can be waiting for another one that comes
/// later, and the cloud takes minutes to give up.
fn together<T, P>(
    items: &[T],
    pause: Duration,
    mut advance: impl FnMut(&T, &mut Option<P>) -> Result<bool>,
) -> Result<()> {
    let start = Instant::now();
    let mut left: Vec<_> = items.iter().map(|item| (item, None)).collect();
    loop {
        let mut problem = None;
        left.retain_mut(|(item, asked)| {
            let done = advance(item, asked);
            let is_left = !matches!(done, Ok(true));
            problem = done.err().or(problem.take());
            is_left
        });
        match problem {
            Some(error) if start.elapsed() > DELETE_LIMIT || error.code != Code::Cloud => {
                return Err(error);
            }
            _ if left.is_empty() => return Ok(()),
            _ => thread::sleep(pause),
        }
    }
}

fn failure(event: &Value, kind: &str, name: &str) -> Error {
    let said = ["StatusMessage", "ErrorCode"].map(|name| event[name].as_str().unwrap_or_default());
    let said = said
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    Error::new(Code::Cloud, format!("{kind} {name}: {said}"))
}

/// Waits until something that was asked for ends, well or badly. Returns the last that is known of it.
fn finish(cloud: &Aws, mut event: Value) -> Result<Value> {
    let start = Instant::now();
    while is_running(&event) && start.elapsed() <= REQUEST_LIMIT {
        thread::sleep(PAUSE);
        event = progress(cloud, &event)?;
    }
    Ok(event)
}

fn is_running(event: &Value) -> bool {
    let status = event["OperationStatus"].as_str().unwrap_or_default();
    ["PENDING", "IN_PROGRESS"].contains(&status)
}

/// How something that was asked for goes now.
fn progress(cloud: &Aws, event: &Value) -> Result<Value> {
    let asked = json!({ "RequestToken": event["RequestToken"] });
    let mut answer = cloud.tell(RESOURCES, "GetResourceRequestStatus", &asked)?;
    Ok(answer["ProgressEvent"].take())
}

/// Asks for something with a key that can be new, until the cloud knows it everywhere.
fn when_known(ask: impl Fn() -> Result<Value>) -> Result<Value> {
    let start = Instant::now();
    loop {
        match ask() {
            Err(error) if error.code == Code::NoCloudPermission && start.elapsed() < ROLE_LIMIT => {
                thread::sleep(PAUSE);
            }
            answer => return answer,
        }
    }
}

/// The cloud, as whoever has the key of a lab.
fn with(cloud: &Aws, given: &Value) -> Aws {
    let text = |name: &str| given[name].as_str().unwrap_or_default();
    cloud.with_key(Key {
        id: text("AccessKeyId").into(),
        secret: Secret::new(text("SecretAccessKey")),
        session: Some(Secret::new(text("SessionToken"))),
    })
}

/// The key of whoever acts in a role, for an hour, once it can be used. What was sealed and is opened again
/// can do nothing for about ten seconds, and a key that asks for something meanwhile goes on being refused
/// for longer. So each try is with another one.
fn key_of(cloud: &Aws, place: &str) -> Result<Value> {
    let fields = [("RoleArn", place), ("RoleSessionName", ROLE)];
    let is_late = Cell::new(false);
    let given = when_known(|| {
        let mut given = cloud.ask(SESSIONS, "AssumeRole", &fields)?;
        let given = given["AssumeRoleResult"]["Credentials"].take();
        let asked = json!({ "RequestToken": "00000000-0000-0000-0000-000000000000" });
        match with(cloud, &given).tell(RESOURCES, "GetResourceRequestStatus", &asked) {
            Err(error) if error.code == Code::NoCloudPermission => {
                is_late.set(true);
                Err(error)
            }
            // Only whoever can ask is told that there is no such request.
            _ => Ok(given),
        }
    })?;
    if is_late.get() {
        // Some services know it a few seconds after the others.
        thread::sleep(SPREAD);
    }
    Ok(given)
}

impl Amazon {
    /// What is needed to use the key of a lab.
    fn credentials(&self, cloud: &Aws, prefix: &str) -> Result<Value> {
        let settings = self.connections.settings(NAME).unwrap_or_default();
        let account = settings["account"].as_str().unwrap_or_default();
        key_of(
            cloud,
            &format!("arn:aws:iam::{account}:role/{}", role(prefix)),
        )
    }
}

impl Account for Amazon {
    fn refuses(&self, kind: &str) -> bool {
        is_refused(kind)
    }

    fn check_kinds(&self, kinds: &[String]) -> Result<()> {
        needs(&*self.cloud()?, kinds).map(drop)
    }

    fn open(&self, prefix: &str, kinds: &[String], others: &[&Name]) -> Result<()> {
        let cloud = self.cloud()?;
        let needs = needs(&cloud, kinds)?;
        // Changing what one of these does is acting with the permissions of its role.
        let mut lend = Vec::new();
        for (kind, id) in others {
            let lends = match needs.roles.get(kind) {
                None | Some(Roles::Never) => false,
                Some(Roles::Seen) => whole(&cloud, kind, id)?.is_some_and(|own| roles::is_in(&own)),
                Some(Roles::Hidden) => true,
            };
            if lends {
                lend.push(format!("{kind} {id}"));
            }
        }
        if !lend.is_empty() {
            return Err(Error::new(Code::RolesInAccount, lend.join(", ")));
        }
        let (account, who) = cloud.identity()?;
        let name = role(prefix);
        let trust = json!({ "Version": "2012-10-17", "Statement": [{
            "Effect": "Allow",
            "Action": "sts:AssumeRole",
            "Principal": { "AWS": who },
        }] });
        let limit = format!("arn:aws:iam::{account}:policy/{}", super::policy_name());
        let policy = policy(&needs.permissions, &cloud.region);
        let fields = [
            ("RoleName", name.as_str()),
            ("AssumeRolePolicyDocument", &trust.to_string()),
            ("PermissionsBoundary", &limit),
        ];
        match cloud.ask(IDENTITIES, "CreateRole", &fields) {
            Err(error) if error.detail.contains("EntityAlreadyExists") => {}
            made => drop(made?),
        }
        let fields = [
            ("RoleName", name.as_str()),
            ("PolicyName", POLICY),
            ("PolicyDocument", &policy.to_string()),
        ];
        cloud.ask(IDENTITIES, "PutRolePolicy", &fields).map(drop)
    }

    fn seal(&self, prefix: &str) -> Result<()> {
        let fields = [("RoleName", role(prefix)), ("PolicyName", POLICY.into())];
        let fields = fields
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        gone(self.cloud()?.ask(IDENTITIES, "DeleteRolePolicy", &fields))
    }

    fn close(&self, prefix: &str) -> Result<()> {
        self.seal(prefix)?;
        let name = role(prefix);
        gone(
            self.cloud()?
                .ask(IDENTITIES, "DeleteRole", &[("RoleName", &name)]),
        )
    }

    fn enter(&self, prefix: &str) -> Result<Entry> {
        let cloud = self.cloud()?;
        let given = self.credentials(&cloud, prefix)?;
        let text = |name: &str| given[name].as_str().unwrap_or_default();
        let variables = [
            ("AWS_ACCESS_KEY_ID", text("AccessKeyId")),
            ("AWS_SECRET_ACCESS_KEY", text("SecretAccessKey")),
            ("AWS_SESSION_TOKEN", text("SessionToken")),
            ("AWS_DEFAULT_REGION", &cloud.region),
        ];
        let session = json!({
            "sessionId": text("AccessKeyId"),
            "sessionKey": text("SecretAccessKey"),
            "sessionToken": text("SessionToken"),
        });
        let address = match cloud.is_simulated() {
            true => String::new(),
            false => portal(&session, &cloud.region)?,
        };
        Ok(Entry {
            address,
            variables: variables
                .map(|(name, value)| (name, value.to_string()))
                .into(),
        })
    }

    fn list(&self, kinds: &[String]) -> Result<Vec<Resource>> {
        let cloud = self.cloud()?;
        let mut found = Vec::new();
        for kind in kinds {
            let mut next = Value::Null;
            loop {
                let mut asked = json!({ "TypeName": kind });
                if !next.is_null() {
                    asked["NextToken"] = next;
                }
                let mut answer = cloud.tell(RESOURCES, "ListResources", &asked)?;
                found.extend(
                    list(&answer["ResourceDescriptions"])
                        .iter()
                        .map(|one| Resource {
                            kind: kind.clone(),
                            id: one["Identifier"].as_str().unwrap_or_default().to_string(),
                            properties: inside(&one["Properties"]),
                        }),
                );
                next = answer["NextToken"].take();
                if next.is_null() {
                    break;
                }
            }
        }
        // What another lab makes meanwhile, perhaps from another computer, is not of the learner.
        if kinds.iter().any(|kind| kind.starts_with(NETWORKS)) {
            let made = made_here(&cloud)?;
            found.retain(|one| !(one.kind.starts_with(NETWORKS) && made.contains(&one.id)));
        }
        Ok(found)
    }

    fn key(&self, prefix: &str) -> String {
        role(prefix)
    }

    fn find(&self, resources: &[Resource], kind: &str, name: &str) -> Result<Option<Resource>> {
        let cloud = self.cloud()?;
        for known in resources.iter().filter(|known| known.kind == kind) {
            let Some(properties) = whole(&cloud, kind, &known.id)? else {
                continue;
            };
            let whole = Resource {
                properties,
                ..known.clone()
            };
            if has_name(&whole, name) {
                return Ok(Some(whole));
            }
        }
        Ok(None)
    }

    fn make(&self, prefix: &str, kind: &str, name: &str, properties: &Value) -> Result<String> {
        let cloud = self.cloud()?;
        let cloud = with(&cloud, &self.credentials(&cloud, prefix)?);
        let event = create(&cloud, kind, &named(properties, name))?;
        match event["Identifier"].as_str() {
            Some(id) if event["OperationStatus"] == "SUCCESS" => Ok(id.to_string()),
            _ => Err(failure(&event, kind, name)),
        }
    }

    fn remove(&self, resources: &[Resource]) -> Result<()> {
        let cloud = self.cloud()?;
        together(resources, PAUSE, |resource, asked| {
            delete(&cloud, resource, asked)
        })
    }
}

/// Address that opens the console of the cloud with the key of a lab.
fn portal(session: &Value, region: &str) -> Result<String> {
    let unreachable = |error| Error::new(Code::Unreachable, format!("{PORTAL}: {error}"));
    let session = encode(&session.to_string());
    let answer = client::agent(&Trust::System, Duration::from_secs(30))
        .get(format!("{PORTAL}?Action=getSigninToken&Session={session}"))
        .call();
    let said = answer.and_then(|mut answer| answer.body_mut().read_to_string());
    let said: Value = serde_json::from_str(&said.map_err(unreachable)?)?;
    let token = said["SigninToken"].as_str();
    let token = token.ok_or_else(|| Error::new(Code::Cloud, PORTAL))?;
    let target = format!("https://{region}.console.aws.amazon.com/console/home?region={region}");
    let (target, token) = (encode(&target), encode(token));
    Ok(format!(
        "{PORTAL}?Action=login&Destination={target}&SigninToken={token}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aws::tests::cloud;

    #[test]
    fn what_is_deleted_does_not_wait_for_what_it_holds() {
        // The cloud does not end with a network while it has a part, and the part needs a second try.
        let (mut parts, mut tries) = (vec!["part"], 0);
        let mut looks = 0;
        let done = together(&["network", "part"], Duration::ZERO, |item, asked| {
            looks += 1;
            assert!(looks < 10, "it waits for the network");
            if *item == "network" {
                *asked = Some(());
                return Ok(parts.is_empty());
            }
            tries += 1;
            if tries == 1 {
                return Err(Error::new(Code::Cloud, "in use"));
            }
            parts.clear();
            Ok(true)
        });
        done.unwrap();
        assert_eq!(tries, 2);
        // What cannot be solved by waiting is said at once, once all of them have been asked for.
        let mut asked = Vec::new();
        let denied = together(
            &["one", "two"],
            Duration::ZERO,
            |item, _: &mut Option<()>| {
                asked.push(*item);
                Err(Error::new(Code::NoCloudPermission, *item))
            },
        );
        assert_eq!(denied.unwrap_err().code, Code::NoCloudPermission);
        assert_eq!(asked, ["one", "two"]);
    }

    #[test]
    fn what_is_not_there_is_deleted_however_its_deletion_ends() {
        let failed = r#"{ "ProgressEvent": { "OperationStatus": "FAILED", "ErrorCode": "InternalFailure" } }"#;
        let resource = Resource {
            kind: "AWS::EC2::KeyPair".into(),
            id: "lumen".into(),
            properties: Value::Null,
        };
        let missing = r#"{ "__type": "ResourceNotFoundException" }"#;
        let (gone, _) = cloud(&[(200, failed), (400, missing)]);
        assert!(delete(&gone, &resource, &mut None).unwrap());
        // While it is there, what the cloud says is known.
        let there = r#"{ "ResourceDescription": { "Properties": "{}" } }"#;
        let (left, _) = cloud(&[(200, failed), (200, there)]);
        let error = delete(&left, &resource, &mut None).unwrap_err();
        assert!(
            error.detail.ends_with("InternalFailure"),
            "{}",
            error.detail
        );
    }

    #[test]
    fn something_is_not_made_twice_when_its_answer_is_lost() {
        let (cloud, asked) = cloud(&[
            (504, "<html></html>"),
            (
                200,
                r#"{ "ProgressEvent": { "ErrorCode": "AccessDenied" } }"#,
            ),
            (
                200,
                r#"{ "ProgressEvent": { "OperationStatus": "SUCCESS" } }"#,
            ),
        ]);
        let event = create(&cloud, "AWS::EC2::VPC", &json!({})).unwrap();
        assert_eq!(event["OperationStatus"], "SUCCESS");
        let asked = asked.lock().unwrap();
        let once = asked.iter().map(|asked| {
            let asked: Value = serde_json::from_str(asked).unwrap();
            asked["ClientToken"].as_str().unwrap().to_string()
        });
        let once: Vec<_> = once.collect();
        assert_eq!(once[0], once[1]);
        // What was refused would be refused again.
        assert_ne!(once[1], once[2]);
    }

    #[test]
    fn a_key_is_given_once_it_can_be_used() {
        let refused = "<Response><Error><Code>AccessDenied</Code></Error></Response>";
        let given = |id: &str| {
            format!(
                "<Response><AssumeRoleResult><Credentials><AccessKeyId>{id}</AccessKeyId></Credentials></AssumeRoleResult></Response>"
            )
        };
        let (cloud, asked) = cloud(&[
            (403, refused),
            (200, &given("early")),
            (400, r#"{ "__type": "AccessDeniedException" }"#),
            (200, &given("late")),
            (400, r#"{ "__type": "RequestTokenNotFoundException" }"#),
        ]);
        let key = key_of(&cloud, "arn:aws:iam::1:role/lab").unwrap();
        assert_eq!(key["AccessKeyId"], "late");
        assert_eq!(asked.lock().unwrap().len(), 5);
    }

    #[test]
    fn the_key_of_a_lab_only_changes_what_it_needs() {
        let permissions = ["ec2:CreateVpc", "ec2:DeleteVpc", "s3:CreateBucket"];
        let permissions = permissions.map(str::to_string).into();
        let policy = policy(&permissions, "eu-west-1");
        let [looks, changes] = [0, 1].map(|index| &policy["Statement"][index]);
        assert_eq!(strings(&looks["Action"]).count(), 6);
        // The three, and the two with which the application makes something.
        assert_eq!(strings(&changes["Action"]).count(), 5);
        let region = &changes["Condition"]["StringEquals"]["aws:RequestedRegion"];
        assert_eq!(region, "eu-west-1");
    }

    #[test]
    fn something_is_found_by_any_of_its_names() {
        let resource = |properties: Value| Resource {
            kind: "AWS::EC2::VPC".into(),
            id: "vpc-1".into(),
            properties,
        };
        let tagged = resource(json!({ "Tags": [{ "Key": "Name", "Value": "lumen" }] }));
        assert!(has_name(&tagged, "lumen") && has_name(&tagged, "vpc-1"));
        assert!(!has_name(&tagged, "other"));
        assert!(has_name(
            &resource(json!({ "BucketName": "lumen" })),
            "lumen"
        ));
        let other = resource(json!({ "Tags": [{ "Key": "Team", "Value": "lumen" }] }));
        assert!(!has_name(&other, "lumen"));
        let made = named(&other.properties, "lumen");
        assert_eq!(list(&made["Tags"]).len(), 2);
        assert!(has_name(&resource(made), "lumen"));
        let bucket = json!({ "BucketName": "lumen" });
        assert_eq!(named(&bucket, "lumen"), bucket);
    }
}
