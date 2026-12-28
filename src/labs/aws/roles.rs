//! What works with a role lends its permissions to whoever can change what it does. Here it is known, by
//! what the cloud says about each kind of things, which ones can have a role and which ones have it.

use serde_json::Value;
use standard::certification::strings;

/// They run something in machines that are already there, each one with its role.
const RUNNERS: [&str; 2] = ["AWS::SSM::Association", "AWS::SSM::MaintenanceWindowTask"];
/// They cannot exist without a role, so it is known before asking the cloud. It says the same of any other one
/// when a lab is going to be made.
const WITH_ROLE: [&str; 11] = [
    "AWS::CodeBuild::Project",
    "AWS::CodeDeploy::DeploymentGroup",
    "AWS::CodePipeline::Pipeline",
    "AWS::EKS::Cluster",
    "AWS::EKS::Nodegroup",
    "AWS::Glue::Crawler",
    "AWS::Glue::Job",
    "AWS::Lambda::Function",
    "AWS::Pipes::Pipe",
    "AWS::SageMaker::NotebookInstance",
    "AWS::StepFunctions::StateMachine",
];
/// The permissions to do the same, which other kinds also ask for.
const ORDERS: [&str; 10] = [
    "ssm:CreateAssociation",
    "ssm:RegisterTaskWithMaintenanceWindow",
    "ssm:SendCommand",
    "ssm:StartAssociationsOnce",
    "ssm:StartAutomationExecution",
    "ssm:StartSession",
    "ssm:UpdateAssociation",
    "ssm:UpdateDocument",
    "ssm:UpdateDocumentDefaultVersion",
    "ssm:UpdateMaintenanceWindowTask",
];
/// The one to give a role to something.
const GIVE: &str = "iam:PassRole";

pub fn runs_in_others(kind: &str) -> bool {
    RUNNERS.contains(&kind)
}

pub fn has_always_one(kind: &str) -> bool {
    WITH_ROLE.contains(&kind)
}

pub fn is_order(permission: &str) -> bool {
    // One for several things can have any of them.
    ORDERS.contains(&permission) || (permission.starts_with("ssm:") && permission.contains('*'))
}

/// How what is already there of a kind can have a role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Roles {
    Never,
    /// It is in its properties.
    Seen,
    /// The cloud does not say whether it has one.
    Hidden,
}

/// As a word of its own: `ControlEvent` has the same letters.
fn is_name(name: &str) -> bool {
    let is_start = ["role", "ROLE"].iter().any(|word| name.starts_with(word));
    is_start
        || ["Role", "_role", "nstanceProfile"]
            .iter()
            .any(|word| name.contains(word))
}

/// Whether it cannot exist without a role. The key of a lab cannot give one.
pub fn is_required(schema: &Value) -> bool {
    can_be_given(schema) && strings(&schema["required"]).any(is_name)
}

fn can_be_given(schema: &Value) -> bool {
    let handlers = schema["handlers"].as_object().into_iter().flatten();
    let mut permissions = handlers.flat_map(|(_, handler)| strings(&handler["permissions"]));
    permissions.any(|permission| permission == GIVE)
}

pub fn of(schema: &Value) -> Roles {
    let is_hidden = |path: &str| {
        path.split('/').any(is_name)
            // Of what is not understood, nothing is known.
            || at(schema, path).is_none_or(|place| is_declared(schema, place, &mut Vec::new()))
    };
    match () {
        () if strings(&schema["writeOnlyProperties"]).any(is_hidden) => Roles::Hidden,
        () if can_be_given(schema) => Roles::Seen,
        () if is_declared(schema, &schema["properties"], &mut Vec::new()) => Roles::Seen,
        () => Roles::Never,
    }
}

/// Whether some property below has the name of a role. `seen` are the definitions already looked at.
fn is_declared<'a>(schema: &'a Value, place: &'a Value, seen: &mut Vec<&'a str>) -> bool {
    match place {
        Value::Array(items) => items.iter().any(|item| is_declared(schema, item, seen)),
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            if name != "$ref" {
                return is_name(name) || is_declared(schema, value, seen);
            }
            let target = value.as_str().unwrap_or_default();
            if seen.contains(&target) {
                return false;
            }
            seen.push(target);
            is_declared(schema, follow(schema, place), seen)
        }),
        _ => false,
    }
}

/// What a place is, if it only says where that is.
fn follow<'a>(schema: &'a Value, mut place: &'a Value) -> &'a Value {
    // One that goes round has no end.
    for _ in 0..8 {
        let Some(target) = place["$ref"].as_str() else {
            return place;
        };
        let found = schema.pointer(target.trim_start_matches('#'));
        place = found.unwrap_or(&Value::Null);
    }
    &Value::Null
}

/// The declaration of a property, from its path.
fn at<'a>(schema: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.strip_prefix("/properties/")?;
    path.split('/')
        .try_fold(schema, |place, name| below(schema, place, name, 4))
}

/// `depth` is how many declarations without a name can be between both.
fn below<'a>(schema: &'a Value, place: &'a Value, name: &str, depth: u8) -> Option<&'a Value> {
    let place = follow(schema, place);
    if let Some(found) = place["properties"].get(name) {
        return Some(found);
    }
    match name {
        "*" | "items" => return place.get("items"),
        "properties" => return Some(place),
        _ if depth == 0 => return None,
        _ => {}
    }
    let ways = ["oneOf", "anyOf", "allOf"].map(|way| place[way].as_array());
    let ways = ways.into_iter().flatten().flatten();
    let mut ways = ways.chain(place.get("items"));
    ways.find_map(|way| below(schema, way, name, depth - 1))
}

/// Whether something has a role, by its properties.
pub fn is_in(properties: &Value) -> bool {
    match properties {
        Value::String(text) => text.contains(":role/") || text.contains(":instance-profile/"),
        Value::Array(items) => items.iter().any(is_in),
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            let is_empty = match value {
                Value::Null | Value::Bool(false) => true,
                Value::String(text) => text.is_empty(),
                Value::Array(items) => items.is_empty(),
                Value::Object(fields) => fields.is_empty(),
                _ => false,
            };
            (is_name(name) && !is_empty) || is_in(value)
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_a_kind_says_of_itself_tells_whether_it_can_have_a_role() {
        let plain = json!({ "properties": { "CidrBlock": { "type": "string" } } });
        assert_eq!(of(&plain), Roles::Never);
        let given = json!({
            "properties": { "Name": {} },
            "handlers": { "create": { "permissions": [GIVE] } },
        });
        assert_eq!(of(&given), Roles::Seen);
        assert!(!is_required(&given));
        // As a bucket: what it copies has a role, and what the cloud does not say is something else.
        let mut deep = json!({
            "properties": { "Copy": { "$ref": "#/definitions/Copy" } },
            "definitions": {
                "Copy": { "properties": {
                    "Role": { "type": "string" },
                    "Rules": { "type": "array", "items": { "$ref": "#/definitions/Rule" } },
                } },
                "Rule": { "properties": { "Prefix": {}, "Inner": { "$ref": "#/definitions/Rule" } } },
            },
            "writeOnlyProperties": ["/properties/Copy/Rules/*/Prefix", "/properties/Copy/Rules/Inner"],
        });
        assert_eq!(of(&deep), Roles::Seen);
        for hidden in [
            "/properties/Copy",
            "/properties/Copy/Role",
            "/properties/Other",
        ] {
            deep["writeOnlyProperties"] = json!([hidden]);
            assert_eq!(of(&deep), Roles::Hidden, "{hidden}");
        }
    }

    #[test]
    fn a_role_is_found_wherever_it_is() {
        for with in [
            json!({ "IamInstanceProfile": "administrator" }),
            json!({ "Data": [{ "TaskRoleArn": "x" }] }),
            json!({ "roleArn": "x" }),
            json!({ "Target": { "Arn": "arn:aws:iam::1:role/administrator" } }),
        ] {
            assert!(is_in(&with), "{with}");
        }
        for without in [
            json!({ "InstanceId": "i-1", "IamInstanceProfile": "" }),
            json!({ "Copy": { "Role": null }, "Tags": [], "ControlEvent": "x" }),
        ] {
            assert!(!is_in(&without), "{without}");
        }
    }
}
