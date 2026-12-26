//! What is sent, as the protocol writes it.

use super::Area;

/// Everything goes in groups of four bytes.
pub fn padded(size: usize) -> usize {
    size.next_multiple_of(4)
}

/// An order, whose size is written at the end.
pub struct Order(pub Vec<u8>);

impl Order {
    pub fn new(code: u8, detail: u8) -> Self {
        Order(vec![code, detail, 0, 0])
    }

    pub fn short(mut self, value: i32) -> Self {
        self.0.extend((value as u16).to_ne_bytes());
        self
    }

    pub fn long(mut self, value: u32) -> Self {
        self.0.extend(value.to_ne_bytes());
        self
    }

    pub fn bytes(mut self, content: &[u8]) -> Self {
        self.0.extend(content);
        self.0.resize(padded(self.0.len()), 0);
        self
    }

    pub fn area(self, (x, y, width, height): Area) -> Self {
        self.short(x).short(y).short(width).short(height)
    }

    pub fn finish(mut self) -> Vec<u8> {
        let size = (self.0.len() / 4) as u16;
        self.0[2..4].copy_from_slice(&size.to_ne_bytes());
        self.0
    }
}
