//! Reads the answers of the services that speak XML. They only have elements and text, so they become
//! what the others already are.

use serde_json::{Map, Value};

/// None of the answers is so deep.
const DEPTH: usize = 64;

/// What is inside the first element: a text, a list or its elements by their names. `parts` are the names
/// of those that are the parts of a list.
pub fn read(text: &str, parts: &[&str]) -> Option<Value> {
    let mut left = text.trim_start();
    // What is before says how it is written.
    while left.starts_with("<?") || left.starts_with("<!") {
        left = left.split_once('>')?.1.trim_start();
    }
    let (_, value, _) = element(left, parts, 0)?;
    Some(value)
}

/// The name of an element, what it has and what goes after it.
fn element<'a>(text: &'a str, listed: &[&str], depth: usize) -> Option<(&'a str, Value, &'a str)> {
    let (inside, mut left) = text.strip_prefix('<')?.split_once('>')?;
    let is_empty = inside.ends_with('/');
    let name = inside.trim_end_matches('/').split_whitespace().next()?;
    let name = name.rsplit(':').next()?;
    if is_empty {
        return Some((name, Value::Null, left));
    }
    if depth > DEPTH {
        return None;
    }
    let mut parts = Vec::new();
    let mut fields = Map::new();
    let mut said = String::new();
    loop {
        let (before, _) = left.split_once('<')?;
        said.push_str(before);
        left = &left[before.len()..];
        if let Some(rest) = left.strip_prefix("</") {
            left = rest.split_once('>')?.1;
            break;
        }
        let (name, value, rest) = element(left, listed, depth + 1)?;
        match listed.contains(&name) {
            true => parts.push(value),
            false => drop(fields.insert(name.to_string(), value)),
        }
        left = rest;
    }
    let value = match (parts.is_empty(), fields.is_empty()) {
        (false, _) => Value::Array(parts),
        (true, false) => Value::Object(fields),
        (true, true) if said.trim().is_empty() => Value::Null,
        (true, true) => Value::String(plain(&said)),
    };
    Some((name, value, left))
}

fn plain(text: &str) -> String {
    let mut parts = text.split('&');
    let mut plain = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let Some((name, rest)) = part.split_once(';') else {
            plain.push('&');
            plain.push_str(part);
            continue;
        };
        let number = name.strip_prefix('#').and_then(|number| {
            let number = match number.strip_prefix('x') {
                Some(number) => u32::from_str_radix(number, 16),
                None => number.parse(),
            };
            char::from_u32(number.ok()?)
        });
        match (name, number) {
            ("lt", _) => plain.push('<'),
            ("gt", _) => plain.push('>'),
            ("amp", _) => plain.push('&'),
            ("quot", _) => plain.push('"'),
            ("apos", _) => plain.push('\''),
            (_, Some(character)) => plain.push(character),
            _ => plain.push_str(&format!("&{name};")),
        }
        plain.push_str(rest);
    }
    plain
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const LISTED: [&str; 1] = ["item"];

    #[test]
    fn an_answer_is_read_with_its_lists() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
            <Answer xmlns="http://ec2.amazonaws.com/doc/2016-11-15/">
                <requestId>1</requestId>
                <set><item><id>a</id></item><item><id>b &amp; &#x3c;c</id></item></set>
                <none/><blank></blank>
            </Answer>"#;
        let wanted = json!({
            "requestId": "1", "set": [{ "id": "a" }, { "id": "b & <c" }], "none": null, "blank": null,
        });
        assert_eq!(read(text, &LISTED), Some(wanted));
        for wrong in ["", "text", "<a>", "<a><b></a>", "<a", "<a>&"] {
            assert_eq!(read(wrong, &LISTED), None, "{wrong}");
        }
        assert_eq!(read(&"<a>".repeat(100_000), &LISTED), None);
    }
}
