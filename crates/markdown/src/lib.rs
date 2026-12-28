//! Turns the texts of a certification into HTML that is safe to insert in the page.

use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Parser, Tag, TagEnd, html};
use standard::folder::{self, Asset};
use standard::text::{Headings, OPTIONS, gaps};

/// The certification of a text, to which its links lead and which has its files.
#[derive(Clone, Copy)]
pub struct Origin<'a> {
    /// The key that it has in the addresses.
    certification: &'a str,
    /// The one that has its files. Without it, they are those of the installed one, as the pages always are.
    version: Option<&'a str>,
}

impl<'a> Origin<'a> {
    /// That of something that was begun with a version, and stays as it was.
    pub fn of(certification: &'a str, version: &'a str) -> Self {
        Origin {
            certification,
            version: Some(version),
        }
    }

    fn file(&self, path: &str) -> String {
        let certification = self.certification;
        match self.version {
            Some(version) => format!("/content/{certification}/versions/{version}/{path}"),
            None => format!("/content/{certification}/{path}"),
        }
    }
}

/// That of the installed version, by its key.
impl<'a, T: AsRef<str> + ?Sized> From<&'a T> for Origin<'a> {
    fn from(certification: &'a T) -> Self {
        Origin {
            certification: certification.as_ref(),
            version: None,
        }
    }
}

/// Where the characters of a literal text begin, in a part of Unicode without any meaning. Each one is as
/// far from there as its own from the beginning.
const LITERAL: u32 = 0xF_0000;
/// Where there is a literal text without anything. The signs around it would have another meaning alone.
const NOTHING: char = '\u{F0080}';

/// A text to put inside another one with Markdown. It is always read as it is, wherever it is.
pub fn literal(text: &str) -> String {
    if text.is_empty() {
        return NOTHING.into();
    }
    let hide = |c: char| match c.is_ascii() {
        true => char::from_u32(LITERAL + c as u32).unwrap_or(c),
        false => c,
    };
    text.chars().map(hide).collect()
}

/// What a text with others inside says.
pub fn revealed(text: &str) -> String {
    let show = |c: char| {
        let own = (c as u32).checked_sub(LITERAL).and_then(char::from_u32);
        own.filter(char::is_ascii).unwrap_or(c)
    };
    let written = text.chars().filter(|c| *c != NOTHING);
    written.map(show).collect()
}

/// Once its Markdown is known, what is inside a text can be read as it is. Its HTML is a text too.
fn reveal(event: Event) -> Event {
    let text = |text: CowStr| CowStr::from(revealed(&text));
    match event {
        Event::Text(own) | Event::Html(own) | Event::InlineHtml(own) => Event::Text(text(own)),
        Event::Code(own) => Event::Code(text(own)),
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(own))) => {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(text(own))))
        }
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Link {
            link_type,
            dest_url: text(dest_url),
            title: text(title),
            id,
        }),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Image {
            link_type,
            dest_url: text(dest_url),
            title: text(title),
            id,
        }),
        other => other,
    }
}

/// Takes out the gaps that are written in a text or in a piece of code, before anyone can read a value as
/// one of them.
fn mark_gaps(event: Event) -> Vec<Event> {
    let (text, is_code) = match event {
        Event::Text(text) => (text, false),
        Event::Code(text) => (text, true),
        other => return vec![reveal(other)],
    };
    let piece = |text: &str| Event::Text(revealed(text).into());
    let code = |tag: &str| is_code.then(|| Event::InlineHtml(tag.to_string().into()));
    let mut events = Vec::from_iter(code("<code>"));
    let mut rest = &*text;
    for id in gaps(&text) {
        let gap = format!("{{{{gap.{id}}}}}");
        let (before, after) = rest.split_once(&gap).unwrap_or((rest, ""));
        let mark = format!("<span data-gap=\"{}\">{}</span>", escape(id), escape(&gap));
        events.extend([piece(before), Event::InlineHtml(mark.into())]);
        rest = after;
    }
    events.push(piece(rest));
    events.extend(code("</code>"));
    events
}

pub fn render<'a>(text: &str, origin: impl Into<Origin<'a>>) -> String {
    let events = Parser::new_ext(text, OPTIONS).map(reveal);
    draw(events.collect(), origin.into())
}

/// The same, with a mark where each gap of a question is, for the page to put its field there.
pub fn render_with_gaps<'a>(text: &str, origin: impl Into<Origin<'a>>) -> String {
    let events = Parser::new_ext(text, OPTIONS).flat_map(mark_gaps);
    draw(events.collect(), origin.into())
}

fn draw(mut events: Vec<Event>, origin: Origin) -> String {
    // By what is written in them, as the standard does, and not by what is going to be seen.
    name_headings(&mut events);
    let mut events = events.into_iter();
    let mut seen = Vec::new();
    while let Some(event) = events.next() {
        seen.push(match event {
            Event::Start(Tag::Link { dest_url, .. }) => link(&dest_url, origin),
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let name = description(&mut events);
                Event::InlineHtml(shown(&dest_url, &title, &name, origin).into())
            }
            other => other,
        });
    }
    let mut output = String::new();
    html::push_html(&mut output, seen.into_iter());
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

/// What is written in an image that has just begun, up to its end, which can have links and other images.
fn description<'a>(events: &mut impl Iterator<Item = Event<'a>>) -> String {
    let mut text = String::new();
    let mut open = 1;
    for event in events {
        match event {
            Event::Start(Tag::Image { .. }) => open += 1,
            Event::End(TagEnd::Image) => open -= 1,
            Event::Text(own) | Event::Code(own) => text.push_str(&own),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            _ => {}
        }
        if open == 0 {
            break;
        }
    }
    text
}

/// An image, or what plays a video or a sound, which never starts by itself. The title of these is the
/// file with their subtitles.
fn shown(path: &str, title: &str, name: &str, origin: Origin) -> String {
    let address = |path| escape(&asset(path, origin));
    let tag = match folder::asset(path) {
        Asset::Video => "video",
        Asset::Sound => "audio",
        _ => {
            let title = match title {
                "" => String::new(),
                title => format!(" title=\"{}\"", escape(title)),
            };
            let [address, name] = [address(path), escape(name)];
            return format!("<img src=\"{address}\" alt=\"{name}\"{title} />");
        }
    };
    let track = match title {
        "" => String::new(),
        path => format!("<track kind=\"subtitles\" src=\"{}\">", address(path)),
    };
    format!(
        "<{tag} controls preload=\"metadata\" src=\"{}\" aria-label=\"{}\">{track}</{tag}>",
        address(path),
        escape(name)
    )
}

/// Text of a heading, without its format.
fn plain(events: &[Event]) -> String {
    let texts = events.iter().filter_map(|event| match event {
        Event::Text(text) | Event::Code(text) => Some(text.as_ref()),
        _ => None,
    });
    texts.collect()
}

fn link<'a>(url: &str, origin: Origin) -> Event<'a> {
    let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let html = if let Some(page) = page(path) {
        let hash = if fragment.is_empty() { "" } else { "#" };
        let certification = origin.certification;
        let to = format!("/certifications/{certification}/{page}{hash}{fragment}");
        format!("<a href=\"{}\">", escape(&to))
    } else if is_download(path) {
        format!("<a href=\"{}\" download>", escape(&origin.file(path)))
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
pub fn asset(path: &str, origin: Origin) -> String {
    match is_open(path) && !is_download(path) {
        true => origin.file(path),
        false => String::new(),
    }
}

/// Gives each heading an id made from its text, so that links to `#a-heading` work.
fn name_headings(events: &mut [Event]) {
    let mut headings = Headings::default();
    for start in 0..events.len() {
        if !matches!(events[start], Event::Start(Tag::Heading { .. })) {
            continue;
        }
        let is_end = |event: &Event| matches!(event, Event::End(TagEnd::Heading(_)));
        let end = events[start..].iter().position(is_end).unwrap_or_default();
        let name = headings.name(&plain(&events[start..start + end]));
        if let Event::Start(Tag::Heading { id, .. }) = &mut events[start] {
            *id = Some(name.into());
        }
    }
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
    fn a_literal_text_is_read_as_it_is_wherever_it_is() {
        let values = [
            "a*b*c",
            "_x_",
            "x|y",
            "<b>x</b>",
            "a&amp;b",
            "`",
            "# a",
            "- a",
            "  a",
            "a\\*b",
            "[a](b)",
            "~~a~~",
            "{{gap.a}}",
            "ñ*1*",
            "",
        ];
        for value in values {
            let own = literal(value);
            assert_eq!(revealed(&own), value);
            let shown = escape(value);
            let text = |text: String| render(&text, "k");
            assert_eq!(text(own.clone()), format!("<p>{shown}</p>\n"));
            assert_eq!(
                text(format!("**{own}** b")),
                format!("<p><strong>{shown}</strong> b</p>\n")
            );
            assert_eq!(
                text(format!("`{own}`")),
                format!("<p><code>{shown}</code></p>\n")
            );
            let block = format!("<pre><code class=\"language-sh\">{shown}\n</code></pre>\n");
            assert_eq!(text(format!("```sh\n{own}\n```")), block);
            let table = text(format!("| a | b |\n| --- | --- |\n| {own} | c |"));
            assert!(
                table.contains(&format!("<td>{shown}</td><td>c</td>")),
                "{table}"
            );
        }
        // What it leads to is looked at as any other address.
        let link = |to: &str| render(&format!("[a]({})", literal(to)), "k");
        assert!(link("https://a.example/b_c_").contains("href=\"https://a.example/b_c_\""));
        assert!(!link("javascript:alert(1)").contains("href"));
        assert!(render(&format!("# {}", literal("One 2")), "k").contains("id=\"one-2\""));
        for file in ["a.svg", "a.mp4"] {
            let output = render(&format!("# One ![two](assets/{file}) [three](#one)"), "k");
            assert!(output.starts_with("<h1 id=\"one-two-three\">"), "{output}");
        }
    }

    #[test]
    fn whatever_describes_an_image_is_only_a_text() {
        let own =
            |file: &str, inside: &str| render(&format!("![{inside}](assets/{file}) end"), "k");
        for (inside, expected) in [
            ("See [RFC](https://example.org) diagram", "See RFC diagram"),
            ("one\ntwo `three`", "one two three"),
            ("See ![x](assets/b.svg) y", "See x y"),
            ("a < b", "a &lt; b"),
        ] {
            let image = format!("<img src=\"/content/k/assets/a.svg\" alt=\"{expected}\" />");
            assert_eq!(own("a.svg", inside), format!("<p>{image} end</p>\n"));
            let video = own("a.mp4", inside);
            let name = format!("aria-label=\"{expected}\"></video> end</p>");
            assert!(video.contains(&name), "{video}");
        }
    }

    #[test]
    fn only_what_the_author_writes_is_a_gap() {
        let own = |text: &str| render_with_gaps(&text.replace("VALUE", &literal("{{gap.a}}")), "k");
        let mark = "<span data-gap=\"a\">{{gap.a}}</span>";
        for (text, expected) in [
            (
                "VALUE {{gap.a}}.",
                format!("<p>{{{{gap.a}}}} {mark}.</p>\n"),
            ),
            (
                "**{{gap.a}}** `x VALUE {{gap.a}}`",
                format!("<p><strong>{mark}</strong> <code>x {{{{gap.a}}}} {mark}</code></p>\n"),
            ),
            (
                "```\n<a>={{gap.a}}\nVALUE\n```",
                format!("<pre><code>&lt;a&gt;={mark}\n{{{{gap.a}}}}\n</code></pre>\n"),
            ),
            (
                "<b>{{gap.\"a}}",
                "<p>&lt;b&gt;<span data-gap=\"&quot;a\">{{gap.&quot;a}}</span></p>\n".to_string(),
            ),
        ] {
            assert_eq!(own(text), expected);
        }
        // There is no place for a field in them.
        let output = own("[a](https://a.example/{{gap.a}}) ![b {{gap.a}}](assets/b.svg)");
        assert!(!output.contains("data-gap"), "{output}");
        assert_eq!(render("{{gap.a}}", "k"), "<p>{{gap.a}}</p>\n");
    }

    #[test]
    fn what_was_begun_with_a_version_has_its_files() {
        let text = "![a](assets/a.svg) ![b](assets/b.mp4 \"assets/b.vtt\") [c](files/c.txt) [d](lessons/d.md)";
        let output = render(text, Origin::of("k", "1.2.0"));
        for file in [
            "assets/a.svg",
            "assets/b.mp4",
            "assets/b.vtt",
            "files/c.txt",
        ] {
            assert!(
                output.contains(&format!("\"/content/k/versions/1.2.0/{file}\"")),
                "{output}"
            );
        }
        assert!(
            output.contains("\"/certifications/k/lessons/d\""),
            "{output}"
        );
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
