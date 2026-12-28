//! The score of a mock exam, as the standard says.

use serde_json::{Value, json};
use standard::certification::{list, strings};

/// What an item gives and the most that it could give. Those that do not count have a maximum of 0.
pub type Points = (f64, f64);

/// Whether a part has enough, from 0 to 1. The sums of fractions are not exact.
pub fn reaches(share: f64, minimum: f64) -> bool {
    share >= minimum - 1e-9
}

pub struct Score {
    /// In the scale of the exam.
    pub score: f64,
    pub passed: bool,
    /// The same in each section that asks for a minimum, with that minimum, by its position.
    pub sections: Vec<(usize, f64, f64)>,
    /// Share of the points in each block of the certification, from 0 to 1, by its id.
    pub blocks: Vec<(String, f64)>,
    /// The same in each point of its syllabus.
    pub syllabus: Vec<(String, f64)>,
}

/// `points` are those of each item of the attempt. `failed` takes everything away.
pub fn score(content: &Value, points: &[Points], failed: bool) -> Score {
    let items = || list(&content["items"]).iter().zip(points);
    let share = |of: &dyn Fn(&Value) -> bool| {
        let own = items().filter(|(item, _)| of(item));
        let sum = own.fold((0.0, 0.0), |sum, (_, own)| (sum.0 + own.0, sum.1 + own.1));
        (sum.1 > 0.0).then(|| (sum.0 / sum.1).max(0.0))
    };
    let sections = list(&content["sections"]).iter().enumerate();
    let weighted: Vec<(f64, f64)> = sections
        .filter_map(|(position, section)| {
            let result = share(&|item| item["section"] == position)?;
            Some((section["weight"].as_f64()?, result))
        })
        .collect();
    let result = match weighted.is_empty() {
        true => share(&|_| true).unwrap_or(0.0),
        false => {
            let total: f64 = weighted.iter().map(|(weight, _)| weight).sum();
            weighted
                .iter()
                .map(|(weight, result)| weight * result)
                .sum::<f64>()
                / total
        }
    };
    let result = if failed { 0.0 } else { result };
    let pass = |name: &str| content["pass"][name].as_f64().unwrap_or(0.0);
    let (minimum, maximum) = (pass("minimum"), pass("maximum"));
    let score = minimum + result * (maximum - minimum);
    let sections = list(&content["sections"]).iter().enumerate();
    let sections: Vec<_> = sections
        .filter_map(|(position, section)| {
            let minimum = section["minimum"].as_f64()? / 100.0;
            let share = share(&|item| item["section"] == position)?;
            Some((position, share, minimum))
        })
        .collect();
    let has_all = sections
        .iter()
        .all(|(_, share, minimum)| reaches(*share, *minimum));
    // Share of the items that belong to each one of a list.
    let each = |name: &str, belongs: &dyn Fn(&Value, &str) -> bool| {
        let all = list(&content[name]).iter();
        let shares = all.filter_map(|one| {
            let id = one["id"].as_str()?;
            Some((id.to_string(), share(&|item| belongs(item, id))?))
        });
        shares.collect()
    };
    Score {
        score,
        // The sums of fractions are not exact.
        passed: score >= pass("score") - (maximum - minimum) * 1e-9 && has_all,
        sections,
        blocks: each("blocks", &|item, id| item["block"] == id),
        syllabus: each("syllabus", &|item, id| {
            strings(&item["covers"]).any(|point| point == id)
        }),
    }
}

impl Score {
    pub fn view(&self) -> Value {
        let named = |shares: &[(String, f64)]| -> Value {
            let shares = shares.iter();
            shares
                .map(|(id, share)| json!({ "id": id, "share": share }))
                .collect()
        };
        let sections = self.sections.iter().map(|(position, share, minimum)| {
            json!({ "section": position, "share": share, "minimum": minimum })
        });
        json!({
            "score": self.score,
            "passed": self.passed,
            "sections": sections.collect::<Vec<_>>(),
            "blocks": named(&self.blocks),
            "syllabus": named(&self.syllabus),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::questions;

    fn content(weights: [Option<f64>; 2]) -> Value {
        json!({
            "pass": { "score": 700, "minimum": 100, "maximum": 1000 },
            "sections": weights.map(|weight| weight.map_or(json!({}), |weight| json!({ "weight": weight }))),
            "blocks": [{ "id": "a" }, { "id": "b" }, { "id": "without" }],
            "items": [
                { "section": 0, "block": "a" },
                { "section": 0, "block": "b" },
                { "section": 1, "block": "b" },
            ],
        })
    }

    /// Any other application that says that it reads the standard has to give the same.
    #[test]
    fn every_exam_has_the_score_that_the_standard_says() {
        let cases = standard::conformance::scoring();
        for case in list(&cases["exams"]) {
            let mut content = case.clone();
            let mut points = Vec::new();
            for item in content["items"].as_array_mut().unwrap() {
                // As when it is chosen.
                if case["penalty"].is_number() {
                    item["penalty"] = case["penalty"].clone();
                }
                points.push(questions::points(item, item["fraction"].as_f64()));
            }
            let found = score(&content, &points, false);
            let expected = case["score"].as_f64().unwrap();
            assert!(
                (found.score - expected).abs() < 1e-6,
                "{} {case}",
                found.score
            );
            assert_eq!(found.passed, case["passed"] == true, "{case}");
        }
    }

    #[test]
    fn it_follows_the_example_of_the_standard() {
        let weighted = content([Some(40.0), Some(60.0)]);
        let found = score(&weighted, &[(1.0, 1.0), (0.0, 1.0), (4.0, 5.0)], false);
        assert_eq!(found.score.round(), 712.0);
        assert!(found.passed);
        assert_eq!(found.blocks[0], ("a".to_string(), 1.0));
        assert_eq!(found.blocks[1].1, 4.0 / 6.0);
        assert_eq!(found.blocks.len(), 2);
    }

    #[test]
    fn without_weights_all_the_points_go_together() {
        let content = content([None, None]);
        let of = |points: &[Points]| score(&content, points, false).score;
        assert_eq!(of(&[(1.0, 1.0), (0.0, 1.0), (1.0, 2.0)]), 550.0);
        // A penalty takes points away from the others, but never below the start of the scale.
        assert_eq!(of(&[(1.0, 1.0), (-1.0, 1.0), (1.0, 2.0)]), 325.0);
        assert_eq!(of(&[(-1.0, 1.0), (0.0, 1.0), (0.0, 2.0)]), 100.0);
        let failed = score(&content, &[(1.0, 1.0); 3], true);
        assert!(failed.score == 100.0 && !failed.passed);
    }

    #[test]
    fn a_section_below_its_minimum_does_not_let_pass() {
        let mut content = content([Some(40.0), Some(60.0)]);
        content["sections"][0]["minimum"] = json!(50);
        let of = |first: f64| score(&content, &[(first, 1.0), (0.0, 1.0), (5.0, 5.0)], false);
        assert!(of(1.0).passed);
        let failed = of(0.8);
        assert!(!failed.passed && failed.score > 700.0);
        assert_eq!(failed.sections, [(0, 0.4, 0.5)]);
    }

    #[test]
    fn an_item_counts_in_every_point_that_it_covers() {
        let mut content = content([None, None]);
        content["syllabus"] = json!([{ "id": "x" }, { "id": "y" }, { "id": "without" }]);
        content["items"][0]["covers"] = json!(["x", "y"]);
        content["items"][1]["covers"] = json!(["y"]);
        let found = score(&content, &[(1.0, 1.0), (0.0, 1.0), (1.0, 1.0)], false);
        let expected = [("x".to_string(), 1.0), ("y".to_string(), 0.5)];
        assert_eq!(found.syllabus, expected);
    }

    #[test]
    fn a_section_where_nothing_counts_is_left_out() {
        let content = content([Some(40.0), Some(60.0)]);
        let found = score(&content, &[(1.0, 1.0), (1.0, 1.0), (0.0, 0.0)], false);
        assert_eq!(found.score, 1000.0);
    }

    #[test]
    fn a_score_just_in_the_mark_passes() {
        for mark in 1..100 {
            let content = json!({
                "pass": { "score": mark, "minimum": 0, "maximum": 100 },
                "sections": [{}], "blocks": [], "items": [{ "section": 0 }],
            });
            let points = f64::from(mark);
            assert!(score(&content, &[(points, 100.0)], false).passed, "{mark}");
            assert!(!score(&content, &[(points - 0.01, 100.0)], false).passed);
        }
    }
}
