//! Which of the languages of a certification the learner reads.

/// The same language, another variant of it, or the original one, which is the first.
pub fn closest<'a>(wanted: &str, languages: impl IntoIterator<Item = &'a str>) -> &'a str {
    let base = |language: &str| language.split('-').next().unwrap_or_default().to_string();
    let languages: Vec<_> = languages.into_iter().collect();
    let same = languages.iter().find(|language| **language == wanted);
    let mut similar = languages.iter();
    let similar = || similar.find(|language| base(language) == base(wanted));
    let found = same.or_else(similar).or(languages.first());
    found.copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_language_is_chosen() {
        let languages = ["en", "pt-BR", "es"];
        for (wanted, chosen) in [("es", "es"), ("pt", "pt-BR"), ("es-MX", "es"), ("fr", "en")] {
            assert_eq!(closest(wanted, languages), chosen);
        }
    }
}
