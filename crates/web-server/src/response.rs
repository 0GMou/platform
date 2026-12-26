//! What is answered to the page.

use std::io::{self, Write};

use crate::Error;

type Writer = dyn FnOnce(&mut dyn Write) -> io::Result<()> + Send;

pub enum Body {
    Whole(Vec<u8>),
    /// Writes until the page closes.
    Stream(Box<Writer>),
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Response {
    pub fn new(kind: &str, content: impl Into<Vec<u8>>) -> Self {
        Response {
            status: 200,
            headers: vec![("Content-Type", kind.to_string())],
            body: Body::Whole(content.into()),
        }
    }

    /// To what is not a request that can be read.
    pub fn refusal(error: &Error) -> Self {
        Response {
            status: 400,
            ..Response::new("text/plain; charset=utf-8", error.to_string())
        }
    }

    /// Only the bytes that are asked for, which is how a browser moves inside a video. Anything that is
    /// not a single part is answered whole, as the protocol allows.
    pub fn part(mut self, asked: Option<&str>) -> Self {
        self = self.with("Accept-Ranges", "bytes");
        let Body::Whole(content) = &mut self.body else {
            return self;
        };
        let size = content.len();
        let Some((first, last)) = asked.and_then(|asked| limits(asked, size)) else {
            return self;
        };
        *content = content[first..=last].to_vec();
        self.status = 206;
        self.with("Content-Range", format!("bytes {first}-{last}/{size}"))
    }

    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

/// First and last byte of `bytes=<first>-<last>`, where one of them can be missing.
fn limits(asked: &str, size: usize) -> Option<(usize, usize)> {
    let (first, last) = asked.strip_prefix("bytes=")?.split_once('-')?;
    let end = size.checked_sub(1)?;
    let (first, last) = match (first, last) {
        ("", last) => (size.saturating_sub(last.parse().ok()?), end),
        (first, "") => (first.parse().ok()?, end),
        (first, last) => (first.parse().ok()?, last.parse::<usize>().ok()?.min(end)),
    };
    (first <= last).then_some((first, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_file_is_answered() {
        let ask = |asked| {
            let response = Response::new("video/webm", "0123456789").part(asked);
            let range = response
                .headers
                .iter()
                .find(|(name, _)| *name == "Content-Range");
            let range = range.map(|(_, value)| value.clone()).unwrap_or_default();
            let Body::Whole(content) = response.body else {
                panic!("it is whole");
            };
            (response.status, range, String::from_utf8(content).unwrap())
        };
        for (asked, range, content) in [
            ("bytes=0-", "bytes 0-9/10", "0123456789"),
            ("bytes=2-4", "bytes 2-4/10", "234"),
            ("bytes=8-99", "bytes 8-9/10", "89"),
            ("bytes=-3", "bytes 7-9/10", "789"),
        ] {
            let expected = (206, range.to_string(), content.to_string());
            assert_eq!(ask(Some(asked)), expected, "{asked}");
        }
        for asked in [
            None,
            Some("bytes=10-"),
            Some("bytes=4-2"),
            Some("bytes=0-1,3-4"),
            Some("lines=1-2"),
        ] {
            assert_eq!(
                ask(asked),
                (200, String::new(), "0123456789".into()),
                "{asked:?}"
            );
        }
    }
}
