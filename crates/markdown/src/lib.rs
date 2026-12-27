//! Turns the texts of a certification into HTML that is safe to insert in the page.

use std::collections::BTreeMap;

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd, html};
use standard::folder::{self, Asset};
use standard::text::OPTIONS;

/// `certification` is the key used in the addresses of its lessons and files.
pub fn render(text: &str, certification: &str) -> String {
    let mut events = Vec::new();
    let mut parser = Parser::new_ext(text, OPTIONS);
    while let Some(event) = parser.next() {
        events.push(match event {
            Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
            Event::Start(Tag::Link { dest_url, .. }) => link(&dest_url, certification),
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) if matches!(folder::asset(&dest_url), Asset::Video | Asset::Sound) => {
                let inside = parser.by_ref();
                let inside = inside.take_while(|event| *event != Event::End(TagEnd::Image));
                let name = plain(&inside.collect::<Vec<_>>());
                Event::InlineHtml(player(&dest_url, &title, &name, certification).into())
            }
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
        });
    }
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

/// The files that a text gives to the learner.
pub fn downloads(text: &str) -> Vec<String> {
    let links = Parser::new_ext(text, OPTIONS).filter_map(|event| match event {
        Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url),
        _ => None,
    });
    let paths = links.map(|url| {
        url.split_once('#')
            .map_or(&*url, |(path, _)| path)
            .to_string()
    });
    paths.filter(|path| is_download(path)).collect()
}

/// What plays a video or a sound. It never starts by itself.
fn player(path: &str, subtitles: &str, name: &str, certification: &str) -> String {
    let tag = match folder::asset(path) {
        Asset::Video => "video",
        _ => "audio",
    };
    let address = |path| escape(&asset(path, certification));
    let track = match subtitles {
        "" => String::new(),
        path => format!("<track kind=\"subtitles\" src=\"{}\">", address(path)),
    };
    format!(
        "<{tag} controls preload=\"metadata\" src=\"{}\" aria-label=\"{}\">{track}</{tag}>",
        address(path),
        escape(name)
    )
}

/// Text of some events, without its format.
fn plain(events: &[Event]) -> String {
    let texts = events.iter().filter_map(|event| match event {
        Event::Text(text) | Event::Code(text) => Some(text.as_ref()),
        _ => None,
    });
    texts.collect()
}

fn link<'a>(url: &str, certification: &str) -> Event<'a> {
    let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let html = if let Some(page) = page(path) {
        let hash = if fragment.is_empty() { "" } else { "#" };
        let to = format!("/certifications/{certification}/{page}{hash}{fragment}");
        format!("<a href=\"{}\">", escape(&to))
    } else if is_download(path) {
        let to = format!("/content/{certification}/{path}");
        format!("<a href=\"{}\" download>", escape(&to))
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

/// Page of a lesson, an exercise or an exam. The sets of questions share one.
fn page(path: &str) -> Option<String> {
    let (folder, name) = path.split_once('/')?;
    let (id, extension) = name.rsplit_once('.')?;
    // Another one could lead to an address that is not of a certification.
    if !id
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    match (folder, extension) {
        ("lessons", "md") | ("exercises" | "exams", "toml") => Some(format!("{folder}/{id}")),
        ("questions", "toml") => Some("tests".into()),
        _ => None,
    }
}

/// Path of a file without the folder of its translation, if it is something that the learner sees or
/// downloads.
fn original(path: &str) -> Option<&str> {
    let is_open = folder::is_loose(path) && folder::admits(path);
    let original = match path.strip_prefix("translations/") {
        Some(translated) => translated.split_once('/')?.1,
        None => path,
    };
    (is_open && !original.starts_with("scripts/")).then_some(original)
}

/// Whether the learner can have a file of a certification.
pub fn is_open(path: &str) -> bool {
    original(path).is_some()
}

pub fn is_download(path: &str) -> bool {
    original(path).is_some_and(|path| path.starts_with("files/"))
}

/// Address of something of the folder `assets/`. Anything else has none.
pub fn asset(path: &str, certification: &str) -> String {
    match is_open(path) && !is_download(path) {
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
        let is_end = |event: &Event| matches!(event, Event::End(TagEnd::Heading(_)));
        let end = events[start..].iter().position(is_end).unwrap_or_default();
        let name = slug(&plain(&events[start..start + end]));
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
    let first = Parser::new_ext(text, OPTIONS).next();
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
            "[a](lessons/../../../api/x.md)",
        ] {
            assert!(!render(unsafe_link, "k").contains("href"), "{unsafe_link}");
        }
        assert!(!render("![a](https://example.org/a.png)", "k").contains("example.org"));
        assert!(render("![a](assets/a.svg)", "k").contains("src=\"/content/k/assets/a.svg\""));
    }

    #[test]
    fn videos_have_a_player_and_files_are_downloaded() {
        let video = render(
            "![The *a < b*](assets/a.webm \"translations/es/assets/a.vtt\") b",
            "k",
        );
        let expected = "<p><video controls preload=\"metadata\" src=\"/content/k/assets/a.webm\" \
                        aria-label=\"The a &lt; b\"><track kind=\"subtitles\" \
                        src=\"/content/k/translations/es/assets/a.vtt\"></video> b</p>\n";
        assert_eq!(video, expected);
        assert!(render("![a](assets/a.ogg)", "k").contains("<audio controls"));
        let download = render("[a](translations/es/files/a.txt)", "k");
        assert!(download.contains("\"/content/k/translations/es/files/a.txt\" download>"));
        for hidden in [
            "scripts/a.sh",
            "translations/es/scripts/a.sh",
            "files/../a",
            "labs/a.toml",
        ] {
            assert!(
                !render(&format!("[a]({hidden})"), "k").contains("href"),
                "{hidden}"
            );
        }
    }

    #[test]
    fn only_the_links_to_files_give_them() {
        let text = "[a](files/a.txt#b) `files/b` [c](assets/c.svg) [d][d]\n\n[d]: translations/es/files/d.txt";
        assert_eq!(
            downloads(text),
            ["files/a.txt", "translations/es/files/d.txt"]
        );
    }

    #[test]
    fn links_lead_to_everything_that_can_be_done() {
        let output = render(
            "[a](exercises/one.toml) [b](exams/two.toml) [c](questions/three.toml)",
            "k",
        );
        for page in ["exercises/one", "exams/two", "tests"] {
            let link = format!("href=\"/certifications/k/{page}\"");
            assert!(output.contains(&link), "{output}");
        }
        assert!(render("> [!TIP]\n> a", "k").contains("class=\"markdown-alert-tip\""));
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
