//! The texts that are read as Markdown. A value in them is not: its signs are only what they look like,
//! whether it goes in a sentence, a table or a piece of code.

use serde_json::Value;
use standard::text::Placeholder;

use super::variables::fill_with;

/// Where an exercise has them, with the introduction of its scenario. A `*` is each one of a list.
pub const OF_EXERCISE: [&str; 7] = [
    "introduction",
    "statement",
    "hints",
    "solution",
    "objectives/*/advice",
    "deliverable/instructions",
    "deliverable/checklist",
];
/// The same in a set of questions.
pub const OF_SET: [&str; 8] = [
    "introduction",
    "questions/*/text",
    "questions/*/explanation",
    "questions/*/options/*/text",
    "questions/*/options/*/explanation",
    "questions/*/pairs/*/left",
    "questions/*/pairs/*/right",
    "questions/*/decoys",
];

/// Puts the values in the texts of some places.
pub fn fill(content: &mut Value, places: &[&str], value: &impl Fn(Placeholder) -> Option<String>) {
    let literal = |placeholder: Placeholder| Some(markdown::literal(&value(placeholder)?));
    for place in places {
        for text in find(content, place) {
            fill_with(text, &literal);
        }
    }
}

fn find<'a>(content: &'a mut Value, place: &str) -> Vec<&'a mut Value> {
    place.split('/').fold(vec![content], |found, name| {
        let inside = found.into_iter().flat_map(|value| match name {
            "*" => value.as_array_mut().into_iter().flatten().collect(),
            _ => value.get_mut(name).into_iter().collect::<Vec<_>>(),
        });
        inside.collect()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_the_texts_of_some_places_are_filled() {
        let mut exercise = json!({
            "statement": "a {{var.x}}", "title": "{{var.x}}", "hints": ["{{var.x}}", "b"],
            "objectives": [{ "advice": "{{var.x}}", "title": "{{var.x}}" }, { "title": "c" }],
        });
        fill(&mut exercise, &OF_EXERCISE, &|_| Some("*1*".into()));
        for place in ["/statement", "/hints/0", "/objectives/0/advice"] {
            let text = exercise.pointer(place).unwrap().as_str().unwrap();
            assert!(markdown::render(text, "k").contains("*1*"), "{place}");
        }
        for place in ["/title", "/objectives/0/title"] {
            assert_eq!(exercise.pointer(place).unwrap(), "{{var.x}}");
        }
    }
}
