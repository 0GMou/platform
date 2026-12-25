//! Turns the texts of a certification into HTML that is safe to insert in the page.

use std::collections::BTreeMap;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};

/// `certification` is the key used in the addresses of its lessons and images.
pub fn render(text: &str, certification: &str) -> String {
    let mut events: Vec<Event> = Parser::new_ext(text, Options::ENABLE_TABLES)
        .map(|event| match event {
            Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
            Event::Start(Tag::Link { dest_url, .. }) => link(&dest_url, certification),
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => Event::Start(Tag::Image {
                link_type,
                dest_url: asset(&dest_url, certification).into(),
                title,
                id,
            }),
            other => other,
        })
        .collect();
    name_headings(&mut events);
    let mut output = String::new();
    html::push_html(&mut output, events.into_iter());
    // The page does not admit styles inside the HTML. In a text, `<` would be escaped.
    for side in ["left", "center", "right"] {
        for cell in ["<th", "<td"] {
            let style = format!("{cell} style=\"text-align: {side}\"");
            output = output.replace(&style, &format!("{cell} class=\"align-{side}\""));
        }
    }
    output
}

fn link<'a>(url: &str, certification: &str) -> Event<'a> {
    let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let lesson = path
        .strip_prefix("lessons/")
        .and_then(|path| path.strip_suffix(".md"));
    let html = if let Some(lesson) = lesson {
        let hash = if fragment.is_empty() { "" } else { "#" };
        let to = format!("/certifications/{certification}/lessons/{lesson}{hash}{fragment}");
        format!("<a href=\"{}\">", escape(&to))
    } else if path.is_empty() {
        format!("<a href=\"{}\">", escape(url))
    } else if url.starts_with("https://") || url.starts_with("http://") {
        let url = escape(url);
        format!("<a href=\"{url}\" target=\"_blank\" rel=\"noopener noreferrer\">")
    } else {
        "<a>".to_string()
    };
    Event::InlineHtml(html.into())
}

/// Address of something of the folder `assets/`. Anything else has none.
pub fn asset(path: &str, certification: &str) -> String {
    match path.starts_with("assets/") {
        true => format!("/content/{certification}/{path}"),
        false => String::new(),
    }
}

/// Gives each heading an id made from its text, so that links to `#a-heading` work.
fn name_headings(events: &mut [Event]) {
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    for start in 0..events.len() {
        if !matches!(events[start], Event::Start(Tag::Heading { .. })) {
            continue;
        }
        let text: String = events[start..]
            .iter()
            .take_while(|event| !matches!(event, Event::End(TagEnd::Heading(_))))
            .filter_map(|event| match event {
                Event::Text(text) | Event::Code(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        let name = slug(&text);
        let times = used.entry(name.clone()).or_default();
        let name = match *times {
            0 => name,
            times => format!("{name}-{times}"),
        };
        *times += 1;
        if let Event::Start(Tag::Heading { id, .. }) = &mut events[start] {
            *id = Some(name.into());
        }
    }
}

fn slug(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' | '-' => Some('-'),
            '_' => Some('_'),
            c => c.is_alphanumeric().then_some(c),
        })
        .collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Whether a text already starts with its own title.
pub fn has_title(text: &str) -> bool {
    let first = Parser::new_ext(text, Options::ENABLE_TABLES).next();
    let level = match first {
        Some(Event::Start(Tag::Heading { level, .. })) => Some(level),
        _ => None,
    };
    level == Some(HeadingLevel::H1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_is_shown_as_text() {
        let output = render(
            "<script>alert(1)</script>\n\na <img src=x onerror=y> b",
            "k",
        );
        assert!(!output.contains("<script") && !output.contains("<img"));
        assert!(output.contains("&lt;script&gt;") && output.contains("&lt;img"));
    }

    #[test]
    fn links_only_lead_to_known_places() {
        let output = render(
            "[a](lessons/one.md#two) [b](#two) [c](https://example.org/?a=1&b=\")",
            "k",
        );
        assert!(output.contains("<a href=\"/certifications/k/lessons/one#two\">a</a>"));
        assert!(output.contains("<a href=\"#two\">b</a>"));
        assert!(output.contains("target=\"_blank\" rel=\"noopener noreferrer\">c</a>"));
        for unsafe_link in [
            "[a](javascript:alert(1))",
            "[a](/api/quit)",
            "[a](data:text/html,x)",
        ] {
            assert!(!render(unsafe_link, "k").contains("href"), "{unsafe_link}");
        }
        assert!(!render("![a](https://example.org/a.png)", "k").contains("example.org"));
        assert!(render("![a](assets/a.svg)", "k").contains("src=\"/content/k/assets/a.svg\""));
    }

    #[test]
    fn tables_and_headings_have_what_the_page_needs() {
        let output = render("# One `two`\n\n# One two\n\n| a |\n| ---: |\n| 1 |\n", "k");
        assert!(output.contains("<h1 id=\"one-two\">") && output.contains("<h1 id=\"one-two-1\">"));
        assert!(output.contains("class=\"align-right\"") && !output.contains("style="));
        assert!(render("`style=\"text-align: right\"`", "k").contains("text-align"));
    }

    #[test]
    fn the_title_is_recognised() {
        assert!(has_title("# One\n\ntext") && !has_title("## One") && !has_title("text\n# One"));
    }
}
