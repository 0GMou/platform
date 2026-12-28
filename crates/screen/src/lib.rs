//! What a terminal would show of what a program writes, as plain text: without colours nor movements.

/// What has been written until now.
#[derive(Default)]
pub struct Screen {
    lines: Vec<u8>,
    line: Vec<u8>,
    /// Position in the line in which it writes.
    place: usize,
    escape: Escape,
}

#[derive(Default, PartialEq, Eq)]
enum Escape {
    #[default]
    None,
    Begun,
    /// It ends with a letter.
    Order,
    /// It ends with a bell, or with another escape.
    Title,
}

impl Screen {
    pub fn add(&mut self, content: &[u8]) {
        for byte in content {
            self.escape = match (&self.escape, byte) {
                (Escape::None, 0x1b) => Escape::Begun,
                (Escape::None, _) => {
                    self.show(*byte);
                    Escape::None
                }
                (Escape::Begun, b'[') => Escape::Order,
                (Escape::Begun, b']') => Escape::Title,
                // Those that choose a set of letters have one more.
                (Escape::Begun, b'(' | b')' | b'#') => Escape::Begun,
                (Escape::Begun, _) => Escape::None,
                (Escape::Order, 0x40..=0x7e) => Escape::None,
                (Escape::Order, _) => Escape::Order,
                (Escape::Title, 0x07) => Escape::None,
                (Escape::Title, 0x1b) => Escape::Begun,
                (Escape::Title, _) => Escape::Title,
            };
        }
    }

    fn show(&mut self, byte: u8) {
        match byte {
            b'\n' => self.end_line(),
            b'\r' => self.place = 0,
            0x08 => self.place = self.place.saturating_sub(1),
            b'\t' | 0x20..=0x7e | 0x80.. => {
                // What is written over a line that began again takes its place.
                match self.line.get_mut(self.place) {
                    Some(old) => *old = byte,
                    None => self.line.push(byte),
                }
                self.place += 1;
            }
            _ => {}
        }
    }

    /// Goes on in a new line.
    pub fn end_line(&mut self) {
        self.lines.append(&mut self.line);
        self.lines.push(b'\n');
        self.place = 0;
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.line.clear();
        self.place = 0;
    }

    /// How much it keeps.
    pub fn size(&self) -> usize {
        self.lines.len() + self.line.len()
    }

    /// The last line, which is the only one that has not ended. The spaces that are left after the place in
    /// which it writes only erase what there was.
    pub fn line(&self) -> String {
        let last = self.line.iter().rposition(|byte| *byte != b' ');
        let end = last.map_or(0, |last| last + 1).max(self.place);
        String::from_utf8_lossy(&self.line[..end]).into_owned()
    }

    pub fn text(&self) -> String {
        let all = [&self.lines[..], &self.line].concat();
        let all = String::from_utf8_lossy(&all).into_owned();
        // Some leave spaces where they erased something.
        let lines = all.split('\n').map(str::trim_end);
        lines.collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_seen_stays() {
        let mut screen = Screen::default();
        // A title, a color, and a line that is written again over itself.
        screen.add(b"\x1b]0;title\x07\x1b[1;31mred\x1b[0m  \r\nabcd\rxy\x08z");
        assert_eq!(screen.text(), "red\nxzcd");
        assert_eq!(screen.line(), "xzcd");
        screen.end_line();
        assert_eq!((screen.line(), screen.size()), (String::new(), 11));
        screen.clear();
        assert_eq!(screen.text(), "");
    }

    #[test]
    fn spaces_after_the_cursor_are_not_there() {
        let mut screen = Screen::default();
        // As those that do not know which terminal they have write the line again.
        screen.add(b"[admin@R1] > bye\r[admin@R1] >         \r[admin@R1] > ");
        assert_eq!(screen.line(), "[admin@R1] > ");
        screen.add(b"x\r");
        assert_eq!(screen.line(), "[admin@R1] > x");
    }
}
