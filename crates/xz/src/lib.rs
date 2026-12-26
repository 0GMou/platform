//! Reads the files that `xz` makes, as its author describes them: <https://tukaani.org/xz/xz-file-format.txt>
//! and, for what is inside, <https://www.7-zip.org/sdk.html>. What the format has for programs, which are
//! the filters of each processor, is refused.

use std::io::{self, BufRead, Error, ErrorKind, Read};

use sha2::{Digest, Sha256};

/// Largest memory of what was already read that a file can ask for. `xz -9` asks for 64 MiB.
const MEMORY_LIMIT: usize = 256 << 20;
/// What a piece can fill, at most.
const PIECE: usize = 1 << 21;
const NOT_EMPTY: &str = "there is something where there should be nothing";

fn wrong(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, format!("xz: {what}"))
}

/// A sum of redundancy. The one of 32 bits only uses the lowest half.
#[derive(Clone, Copy)]
struct Crc {
    tables: &'static [[u64; 256]; 8],
    sum: u64,
    /// The bits that it has.
    mask: u64,
}

impl Crc {
    const SMALL: Self = Self::new(&CRC32, 0xffff_ffff);
    const LARGE: Self = Self::new(&CRC64, u64::MAX);

    const fn new(tables: &'static [[u64; 256]; 8], mask: u64) -> Self {
        Crc {
            tables,
            sum: mask,
            mask,
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        let (groups, rest) = bytes.as_chunks::<8>();
        for group in groups {
            let bytes = (self.sum ^ u64::from_le_bytes(*group)).to_le_bytes();
            let parts = bytes.iter().zip(self.tables.iter().rev());
            self.sum = parts.fold(0, |sum, (byte, table)| sum ^ table[usize::from(*byte)]);
        }
        for byte in rest {
            self.sum = (self.sum >> 8) ^ self.tables[0][usize::from(self.sum as u8 ^ byte)];
        }
    }

    fn finish(self) -> [u8; 8] {
        (self.sum ^ self.mask).to_le_bytes()
    }
}

static CRC32: [[u64; 256]; 8] = tables(0xedb8_8320);
static CRC64: [[u64; 256]; 8] = tables(0xc96c_5795_d787_0f42);

/// What each byte adds to a sum, when it has from none to seven more behind it.
const fn tables(polynomial: u64) -> [[u64; 256]; 8] {
    let mut tables = [[0; 256]; 8];
    let mut index = 0;
    while index < 256 {
        let mut sum = index as u64;
        let mut bit = 0;
        while bit < 8 {
            sum = (sum >> 1) ^ ((sum & 1) * polynomial);
            bit += 1;
        }
        tables[0][index] = sum;
        index += 1;
    }
    let mut behind = 1;
    while behind < 8 {
        let mut index = 0;
        while index < 256 {
            let sum: u64 = tables[behind - 1][index];
            tables[behind][index] = (sum >> 8) ^ tables[0][(sum & 0xff) as usize];
            index += 1;
        }
        behind += 1;
    }
    tables
}

/// Whether the sum of some bytes is the one that comes with them.
fn is_right(bytes: &[u8], said: &[u8]) -> bool {
    let mut sum = Crc::SMALL;
    sum.update(bytes);
    sum.finish()[..4] == *said
}

/// Numbers of a variable size: seven bits in each byte, the lowest ones first.
fn number(source: &mut impl Read) -> io::Result<u64> {
    let mut value = 0;
    for place in 0..9 {
        let [byte] = take(source)?;
        value |= u64::from(byte & 0x7f) << (7 * place);
        if byte < 0x80 {
            // Each number can only be written in one way.
            return match byte == 0 && place > 0 {
                true => Err(wrong("a number is wrong")),
                false => Ok(value),
            };
        }
    }
    Err(wrong("a number is wrong"))
}

fn take<const SIZE: usize>(source: &mut impl Read) -> io::Result<[u8; SIZE]> {
    let mut bytes = [0; SIZE];
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The source, counting what is read from it.
struct Counted<R> {
    source: R,
    count: u64,
}

impl<R: BufRead> Read for Counted<R> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(target)?;
        self.count += read as u64;
        Ok(read)
    }
}

/// The sum of what a block has, of the kind that the file says.
enum Sum {
    None,
    /// With how many bytes of it are written.
    Crc(Crc, usize),
    Sha256(Box<Sha256>),
}

impl Sum {
    fn new(kind: u8) -> io::Result<Self> {
        Ok(match kind {
            0 => Sum::None,
            1 => Sum::Crc(Crc::SMALL, 4),
            4 => Sum::Crc(Crc::LARGE, 8),
            10 => Sum::Sha256(Box::default()),
            _ => return Err(wrong("its sum is of an unknown kind")),
        })
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Sum::None => {}
            Sum::Crc(sum, _) => sum.update(bytes),
            Sum::Sha256(sum) => sum.update(bytes),
        }
    }

    fn finish(self) -> Vec<u8> {
        match self {
            Sum::None => Vec::new(),
            Sum::Crc(sum, size) => sum.finish()[..size].to_vec(),
            Sum::Sha256(sum) => sum.finalize().to_vec(),
        }
    }
}

/// A block that is being read.
struct Block {
    start: u64,
    /// Its sizes, packed and not, if it says them before its content.
    said: [Option<u64>; 2],
    size: u64,
    sum: Sum,
    content: Content,
}

pub struct XzReader<R> {
    source: Counted<R>,
    /// Kind of sum of its blocks, once it has begun.
    kind: Option<u8>,
    block: Option<Block>,
    /// Sizes of the blocks that were read. The file repeats them at its end.
    blocks: Vec<[u64; 2]>,
    has_ended: bool,
}

impl<R: BufRead> XzReader<R> {
    pub fn new(source: R) -> Self {
        XzReader {
            source: Counted { source, count: 0 },
            kind: None,
            block: None,
            blocks: Vec::new(),
            has_ended: false,
        }
    }

    /// Reads until there is something to give, or the file ends.
    fn advance(&mut self) -> io::Result<()> {
        let Some(kind) = self.kind else {
            return self.begin();
        };
        let Some(block) = &mut self.block else {
            return self.begin_block(kind);
        };
        if let Some(piece) = block.content.advance(&mut self.source)? {
            block.size += piece.len() as u64;
            block.sum.update(piece);
            return Ok(());
        }
        let block = self.block.take().unwrap();
        let packed = self.source.count - block.start;
        self.pad(packed)?;
        let sum = block.sum.finish();
        let mut said = vec![0; sum.len()];
        self.source.read_exact(&mut said)?;
        let sizes = [packed, block.size];
        let is_said = |(said, size): (&Option<u64>, &u64)| said.is_none_or(|said| said == *size);
        if said != sum || !block.said.iter().zip(&sizes).all(is_said) {
            return Err(wrong("a block is damaged"));
        }
        let last = self.blocks.last_mut().unwrap();
        *last = [last[0] + packed + sum.len() as u64, block.size];
        Ok(())
    }

    /// Everything begins in a multiple of four.
    fn pad(&mut self, size: u64) -> io::Result<()> {
        for _ in size..size.next_multiple_of(4) {
            if take(&mut self.source)? != [0] {
                return Err(wrong(NOT_EMPTY));
            }
        }
        Ok(())
    }

    fn begin(&mut self) -> io::Result<()> {
        // A file can have others behind it, with zeros between them.
        while self.source.count > 0 {
            match self.source.source.fill_buf()?.first().copied() {
                None => {
                    self.has_ended = true;
                    return Ok(());
                }
                Some(0) if take(&mut self.source)? != [0; 4] => return Err(wrong(NOT_EMPTY)),
                Some(0) => {}
                Some(_) => break,
            }
        }
        let start: [u8; 12] = take(&mut self.source)?;
        if !start.starts_with(b"\xfd7zXZ\0\0") || !is_right(&start[6..8], &start[8..]) {
            return Err(wrong("it does not begin as it should"));
        }
        Sum::new(start[7])?;
        self.kind = Some(start[7]);
        Ok(())
    }

    fn begin_block(&mut self, kind: u8) -> io::Result<()> {
        let [size] = take(&mut self.source)?;
        if size == 0 {
            return self.finish(kind);
        }
        let mut header = vec![0; (usize::from(size) + 1) * 4];
        header[0] = size;
        self.source.read_exact(&mut header[1..])?;
        let (header, sum) = header.split_at(header.len() - 4);
        if !is_right(header, sum) {
            return Err(wrong("a block is damaged"));
        }
        let (flags, mut rest) = (header[1], &header[2..]);
        let mut said = [None; 2];
        for (index, said) in said.iter_mut().enumerate() {
            if flags & (0x40 << index) != 0 {
                *said = Some(number(&mut rest)?);
            }
        }
        // Only one filter, which is the one that packs.
        let filter = [number(&mut rest)?, number(&mut rest)?];
        if flags & 0x3f != 0 || filter != [0x21, 1] {
            return Err(wrong("it uses a filter that is not supported"));
        }
        let [memory] = take(&mut rest)?;
        if rest.iter().any(|byte| *byte != 0) || memory > 40 {
            return Err(wrong("a block is damaged"));
        }
        let memory = (2 | u64::from(memory & 1)) << (memory / 2 + 11);
        let memory = usize::try_from(memory).unwrap_or(usize::MAX);
        if memory > MEMORY_LIMIT {
            return Err(wrong("it needs too much memory"));
        }
        self.blocks.push([header.len() as u64 + 4, 0]);
        self.block = Some(Block {
            start: self.source.count,
            said,
            size: 0,
            sum: Sum::new(kind)?,
            content: Content::new(memory),
        });
        Ok(())
    }

    /// The end repeats the sizes of the blocks, so that none can be missing.
    fn finish(&mut self, kind: u8) -> io::Result<()> {
        let start = self.source.count - 1;
        let mut sum = Crc::SMALL;
        sum.update(&[0]);
        let mut summed = Summed(&mut self.source, &mut sum);
        let mut is_whole = number(&mut summed)? == self.blocks.len() as u64;
        for block in self.blocks.drain(..) {
            is_whole = is_whole && [number(&mut summed)?, number(&mut summed)?] == block;
        }
        if !is_whole {
            return Err(wrong("there are blocks missing"));
        }
        let size = self.source.count - start;
        self.pad(size)?;
        sum.update(&[0; 3][..(size.next_multiple_of(4) - size) as usize]);
        let said = take::<4>(&mut self.source)?;
        let size = (self.source.count - start) / 4 - 1;
        let end: [u8; 12] = take(&mut self.source)?;
        if said != sum.finish()[..4]
            || !is_right(&end[4..10], &end[..4])
            || end[4..8] != (size as u32).to_le_bytes()
            || end[8..] != [0, kind, b'Y', b'Z']
        {
            return Err(wrong("its end is damaged"));
        }
        self.kind = None;
        Ok(())
    }
}

struct Summed<'a, R>(&'a mut R, &'a mut Crc);

impl<R: Read> Read for Summed<'_, R> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        let read = self.0.read(target)?;
        self.1.update(&target[..read]);
        Ok(read)
    }
}

impl<R: BufRead> Read for XzReader<R> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        while !self.has_ended && !target.is_empty() {
            if let Some(block) = &mut self.block {
                let read = block.content.give(target);
                if read > 0 {
                    return Ok(read);
                }
            }
            self.advance()?;
        }
        Ok(0)
    }
}

/// What a block has inside: pieces, packed or as they are.
struct Content {
    /// How far back a piece can copy from.
    memory: usize,
    /// What was unpacked, with at least that much of what came before.
    window: Vec<u8>,
    /// Where what was not given yet begins.
    given: usize,
    /// Where what can be copied begins.
    start: usize,
    packed: Vec<u8>,
    /// Nothing can be copied before the first piece that begins from zero.
    has_begun: bool,
    model: Option<Model>,
}

impl Content {
    fn new(memory: usize) -> Self {
        Content {
            memory,
            window: Vec::new(),
            given: 0,
            start: 0,
            packed: Vec::new(),
            has_begun: false,
            model: None,
        }
    }

    fn give(&mut self, target: &mut [u8]) -> usize {
        let rest = &self.window[self.given..];
        let size = rest.len().min(target.len());
        target[..size].copy_from_slice(&rest[..size]);
        self.given += size;
        size
    }

    /// Unpacks the next piece, once the one before was given. There is none at the end.
    fn advance(&mut self, source: &mut impl Read) -> io::Result<Option<&[u8]>> {
        let [control] = take(source)?;
        if control == 0 {
            return Ok(None);
        }
        // What cannot be copied any more is forgotten, but not each time, because it moves the rest.
        if self.window.len() > 2 * self.memory + PIECE {
            // The model depends on the last bits of the place.
            let old = (self.window.len() - self.start).saturating_sub(self.memory) & !15;
            self.window.drain(..self.start + old);
            self.start = 0;
            self.given = self.window.len();
        }
        let from = self.window.len();
        if control == 1 || control >= 0xe0 {
            self.start = from;
            self.has_begun = true;
            self.model = None;
        }
        if !self.has_begun || (3..0x80).contains(&control) {
            return Err(wrong("a piece is damaged"));
        }
        let size = usize::from(u16::from_be_bytes(take(source)?)) + 1;
        if control < 0x80 {
            self.window.resize(from + size, 0);
            source.read_exact(&mut self.window[from..])?;
            return Ok(Some(&self.window[from..]));
        }
        let size = size + (usize::from(control & 0x1f) << 16);
        let packed = usize::from(u16::from_be_bytes(take(source)?)) + 1;
        if control >= 0xc0 {
            let [properties] = take(source)?;
            self.model = Some(Model::new(properties)?);
        }
        let model = self.model.as_mut();
        let model = model.ok_or_else(|| wrong("a piece is damaged"))?;
        if (0xa0..0xc0).contains(&control) {
            model.reset();
        }
        self.packed.resize(packed, 0);
        source.read_exact(&mut self.packed)?;
        self.window.resize(from + size, 0);
        let farthest = self.memory;
        model.unpack(
            &self.packed,
            &mut self.window[self.start..],
            from - self.start,
            farthest,
        )?;
        Ok(Some(&self.window[from..]))
    }
}

/// How likely it is that a bit is zero, of 2048. It learns from each one.
type Chance = u16;
const EVEN: Chance = 1024;

/// Reads bits, which take less the better they were guessed.
struct Bits<'a> {
    packed: &'a [u8],
    at: usize,
    range: u32,
    code: u32,
}

impl<'a> Bits<'a> {
    fn new(packed: &'a [u8]) -> io::Result<Self> {
        match packed.split_first_chunk::<5>() {
            Some(([0, code @ ..], _)) => Ok(Bits {
                packed,
                at: 5,
                range: u32::MAX,
                code: u32::from_be_bytes(*code),
            }),
            _ => Err(wrong("a piece is damaged")),
        }
    }

    #[inline(always)]
    fn refill(&mut self) {
        if self.range < 1 << 24 {
            self.range <<= 8;
            // If it ends too soon, it is seen at the end of the piece.
            let next = self.packed.get(self.at).copied().unwrap_or(0);
            self.code = (self.code << 8) | u32::from(next);
            self.at += 1;
        }
    }

    #[inline(always)]
    fn guessed(&mut self, chance: &mut Chance) -> usize {
        self.refill();
        let limit = (self.range >> 11) * u32::from(*chance);
        if self.code < limit {
            self.range = limit;
            *chance += (2048 - *chance) >> 5;
            0
        } else {
            self.range -= limit;
            self.code -= limit;
            *chance -= *chance >> 5;
            1
        }
    }

    /// Bits that nobody tried to guess.
    fn plain(&mut self, count: usize) -> usize {
        (0..count).fold(0, |value, _| {
            self.refill();
            self.range >>= 1;
            let bit = self.code >= self.range;
            if bit {
                self.code -= self.range;
            }
            value << 1 | usize::from(bit)
        })
    }

    /// Each bit is guessed knowing the ones before. The first ones are the highest.
    #[inline(always)]
    fn tree<const SIZE: usize>(&mut self, chances: &mut [Chance; SIZE]) -> usize {
        let mut value = 1;
        while value < SIZE {
            value = value << 1 | self.guessed(&mut chances[value]);
        }
        value - SIZE
    }

    /// The first ones are the lowest.
    fn reversed(&mut self, chances: &mut [Chance], count: usize) -> usize {
        let (mut value, mut node) = (0, 1);
        for place in 0..count {
            let bit = self.guessed(&mut chances[node]);
            node = node << 1 | bit;
            value |= bit << place;
        }
        value
    }
}

/// How long a copy is.
struct Length {
    is_long: Chance,
    is_longest: Chance,
    short: [[Chance; 8]; 16],
    long: [[Chance; 8]; 16],
    longest: [Chance; 256],
}

impl Length {
    const NEW: Self = Length {
        is_long: EVEN,
        is_longest: EVEN,
        short: [[EVEN; 8]; 16],
        long: [[EVEN; 8]; 16],
        longest: [EVEN; 256],
    };

    fn read(&mut self, bits: &mut Bits, turn: usize) -> usize {
        if bits.guessed(&mut self.is_long) == 0 {
            2 + bits.tree(&mut self.short[turn])
        } else if bits.guessed(&mut self.is_longest) == 0 {
            10 + bits.tree(&mut self.long[turn])
        } else {
            18 + bits.tree(&mut self.longest)
        }
    }
}

const STATES: usize = 12;
/// In the states before this one, the last thing was a byte and not a copy.
const AFTER_COPY: usize = 7;

/// What is known of the content, with which the next thing is guessed.
struct Model {
    /// Bits of the byte before, and of the place, on which a byte depends.
    before_bits: u32,
    place_mask: usize,
    /// Bits of the place on which everything else depends.
    turn_mask: usize,
    /// What the last things were.
    state: usize,
    /// How far back the last four copies were, less one.
    last: [usize; 4],
    bytes: Vec<[Chance; 0x300]>,
    is_copy: [[Chance; 16]; STATES],
    is_repeated: [Chance; STATES],
    is_not_last: [Chance; STATES],
    is_not_single: [[Chance; 16]; STATES],
    is_not_second: [Chance; STATES],
    is_fourth: [Chance; STATES],
    slot: [[Chance; 64]; 4],
    near: [[Chance; 32]; 10],
    align: [Chance; 16],
    new_length: Length,
    repeated_length: Length,
}

impl Model {
    fn new(properties: u8) -> io::Result<Self> {
        let (rest, before) = (properties / 9, u32::from(properties % 9));
        let (turn, place) = (rest / 5, u32::from(rest % 5));
        if turn > 4 || before + place > 4 {
            return Err(wrong("a piece is damaged"));
        }
        Ok(Self::with(before, (1 << place) - 1, (1 << turn) - 1))
    }

    fn with(before_bits: u32, place_mask: usize, turn_mask: usize) -> Self {
        Model {
            before_bits,
            place_mask,
            turn_mask,
            state: 0,
            last: [0; 4],
            bytes: vec![[EVEN; 0x300]; (place_mask + 1) << before_bits],
            is_copy: [[EVEN; 16]; STATES],
            is_repeated: [EVEN; STATES],
            is_not_last: [EVEN; STATES],
            is_not_single: [[EVEN; 16]; STATES],
            is_not_second: [EVEN; STATES],
            is_fourth: [EVEN; STATES],
            slot: [[EVEN; 64]; 4],
            near: [[EVEN; 32]; 10],
            align: [EVEN; 16],
            new_length: Length::NEW,
            repeated_length: Length::NEW,
        }
    }

    fn reset(&mut self) {
        *self = Self::with(self.before_bits, self.place_mask, self.turn_mask);
    }

    /// Fills the window from `at` on. Copies cannot go back more than `farthest`.
    fn unpack(
        &mut self,
        packed: &[u8],
        window: &mut [u8],
        mut at: usize,
        farthest: usize,
    ) -> io::Result<()> {
        let mut bits = Bits::new(packed)?;
        while at < window.len() {
            let turn = at & self.turn_mask;
            if bits.guessed(&mut self.is_copy[self.state][turn]) == 0 {
                window[at] = self.byte(&mut bits, window, at);
                at += 1;
                continue;
            }
            let length = self.copy(&mut bits, turn);
            let back = self.last[0].saturating_add(1);
            let end = at + length;
            if back > at.min(farthest) || end > window.len() {
                return Err(wrong("a piece is damaged"));
            }
            if back >= length {
                window.copy_within(at - back..end - back, at);
            } else {
                // What it copies includes what it is writing.
                for index in at..end {
                    window[index] = window[index - back];
                }
            }
            at = end;
        }
        bits.refill();
        match bits.code == 0 && bits.at == packed.len() {
            true => Ok(()),
            false => Err(wrong("a piece is damaged")),
        }
    }

    #[inline(always)]
    fn byte(&mut self, bits: &mut Bits, window: &[u8], at: usize) -> u8 {
        let before = at.checked_sub(1).map_or(0, |before| window[before]);
        let place = (at & self.place_mask) << self.before_bits;
        let group = place + (usize::from(before) >> (8 - self.before_bits));
        let chances = &mut self.bytes[group];
        let mut value = 1;
        if self.state >= AFTER_COPY {
            // It is not the one that would go on with the copy, so that one helps until they differ.
            let mut other = usize::from(window[at - 1 - self.last[0]]);
            while value < 0x100 {
                other <<= 1;
                let expected = other & 0x100;
                let bit = bits.guessed(&mut chances[0x100 + expected + value]);
                value = value << 1 | bit;
                if expected >> 8 != bit {
                    break;
                }
            }
        }
        while value < 0x100 {
            value = value << 1 | bits.guessed(&mut chances[value]);
        }
        self.state = match self.state {
            0..4 => 0,
            4..10 => self.state - 3,
            _ => self.state - 6,
        };
        value as u8
    }

    /// Reads how far back the copy is, which stays in `last`, and gives how long it is.
    fn copy(&mut self, bits: &mut Bits, turn: usize) -> usize {
        let state = self.state;
        let after = |byte, copy| if state < AFTER_COPY { byte } else { copy };
        if bits.guessed(&mut self.is_repeated[state]) == 0 {
            self.state = after(7, 10);
            let length = self.new_length.read(bits, turn);
            self.last.rotate_right(1);
            self.last[0] = self.distance(bits, length);
            return length;
        }
        if bits.guessed(&mut self.is_not_last[state]) == 0 {
            if bits.guessed(&mut self.is_not_single[state][turn]) == 0 {
                self.state = after(9, 11);
                return 1;
            }
        } else {
            let which = match bits.guessed(&mut self.is_not_second[state]) {
                0 => 1,
                _ => 2 + bits.guessed(&mut self.is_fourth[state]),
            };
            self.last[..=which].rotate_right(1);
        }
        self.state = after(8, 11);
        self.repeated_length.read(bits, turn)
    }

    fn distance(&mut self, bits: &mut Bits, length: usize) -> usize {
        let slot = bits.tree(&mut self.slot[(length - 2).min(3)]);
        if slot < 4 {
            return slot;
        }
        let count = slot / 2 - 1;
        let start = (2 | slot & 1) << count;
        if slot < 14 {
            return start + bits.reversed(&mut self.near[slot - 4], count);
        }
        let high = bits.plain(count - 4) << 4;
        start + high + bits.reversed(&mut self.align, 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made with `xz --check=sha256 --lzma2=dict=4096`.
    const LARGE: &str = "fd377a585a00000ae1fb0ca10200210100000000372797d6ffff6002205d00000052500a84f99bb28021a969\
        d627e03e065a5f048d53d404ba39570509c15524de9db871593160a19ff96f4973f2c8ea8cba1a8b29692180\
        fe338366af466dec9e898a0b83f03c0e898e3fed5fe79e90d91cff32f4b2e03951ba85f0a4f371d4be754936\
        ef4fe33145e541398a3d680d3986804547ace80ce8dffab3cdb17f43bcbffb3ed810622f37a00b415fbda147\
        5105c5a62547e1f8356bc68b98c7547655a5724e871586b8cad6a2baf18704df70999a8b1e0a3e158098aa80\
        cb2a6cdfb53bf0c4bd2e5faa0f3e4b664290130eff1093f8717859f80bcdff9528460fa9fc7cdefb9a302e56\
        c08f85f38381c065c42553f8f591363105a5b0ee6fc1704d470cd19111aaad601dbaceb127185c5986e96652\
        58bee976ac59e4e55b0508f9c7daadfcfb522b74cd1e5b2042f9dc692d8ec8f25b781c8129b30200742ca979\
        1654bc1cce0fc7ada7147763da37a7eb99000bf3902fb337c854eec7b917bd79fca67b8b7c118d1fa6981c01\
        5b531b5f4a9d1b528a57b54d4d14cbd0acef845f61993b27219f796bdda3e7e0d9b53590814e964435286675\
        ceb1e72623a8f8068bd9f57fd60d1b3f7d77ab8314216ed1d57af33e14536276ac59e4e55b0508f9c7daadfc\
        fb522b74cd1e5b2042f9dd533df82964093b80cb2a6cdfb53bf0c4bd2e5faa0f3e4b664290130eff1093f871\
        7859f80bcdff9528460fa9fc7cdefb9a302e56c08f85f38381c065c42553f8f591363105a5b0ee6fc1704d44\
        68447e90009e00ee0016e8198abf75e978790f451062878091b582a17e4e785359a690a80448f891b5473732\
        bde5915b95349c4f5e9330d7248678b65d84b06681bdbd64e76f1081ec4b6fbf8aceda7d44a7ea6f04bbe471\
        c034531b371012e635cb4dee25b54393e66ea5a6ef37cf833a56657e48f4d07456839c046eccbdd9e88aad97\
        2dff2eeb9a1dbaceb127185c5986e9665258bee976ac59e4e55b0508f9c7daadfcfb522b74cd1e5b2042f9dd\
        533df82964093b80cb2a6cdfb53bf0c4bd2e5faa0f3e4b664290130eff1093f8717859f80bcdff9528460fa9\
        fc7cdefb9a302e56c08f85f38381c065c42553f8f5901d83bca19c0092930348a6085ebebba5ff9fa4c08723\
        a26b2b29a7c67bd292ed51437117455a0001c8068080c001c7f73f01b6e9df1c02000000000a595a";
    /// Made with `xz --check=crc64`.
    const USUAL: &str = "fd377a585a000004e6d6b4460200210116000000742fe5a3e001e900b35d0018080286490fb87cadf6ea2ae9\
        0c6993503ed0089f8f45b497e796ee21cf1ef38bbc3161e27d014cc147ab28765ea0c91f24a9f0102360a66a\
        d1d1161a0774ec16b29de6a83520aa6f565d95f1218bc5adc4ac7e55012affda62ff46296ba9c30fb4f06650\
        c634989725cad0aafcccbfa0103f4268200dcd495b67a67b9905032698947a4e188ced59b94d0aca9f30e31e\
        61ea7e0983744b6373f03948ef4261ad7a54ac45d080a33da2058f432765cb05e30000004c3a45b9ef26a0a6\
        0001cf01ea030000094e0fa5b1c467fb020000000004595a";
    /// Made with `xz --check=crc32 --lzma2=preset=6,lc=1,lp=2,pb=0`.
    const OTHER: &str = "fd377a585a0000016922de360200210116000000742fe5a3e001e900bc1300180842b6e0858eca1e33e0e755\
        281ac4fb7a7743cdf4d71b822089ff03e419325e035c3bd93edfc02ba3a804ad4eb722e8b93c9adaf5439b38\
        0e7727377cfcf6cb597f85a4e96c4a2dd01dc50683e8192095a75ceab6df18000079ccc266d21c230387e70b\
        6f7e1577d537e8286e947593b97b9a62f85f48e3420857897646c945b6425a5f35e9a1b91c8cb3a8f9f7b764\
        1381074a32feb19a995b767b65cf365c51b6ba4712a5d1b0fc35aac91f19f0fef7bd9028b3078c2b59c22500\
        12024f8a0001d401ea03000051bc1ecc3e300d8b020000000001595a";

    fn packed(text: &str) -> Vec<u8> {
        let pairs = text.as_bytes().as_chunks::<2>().0;
        let byte = |pair| u8::from_str_radix(str::from_utf8(pair).unwrap(), 16).unwrap();
        pairs.iter().map(|pair| byte(pair)).collect()
    }

    fn numbers() -> Vec<u8> {
        (0..150)
            .flat_map(|index| format!("{index} ").into_bytes())
            .collect()
    }

    fn read(file: &[u8]) -> io::Result<Vec<u8>> {
        let mut content = Vec::new();
        XzReader::new(file).read_to_end(&mut content)?;
        Ok(content)
    }

    #[test]
    fn what_xz_makes_is_read() {
        // It is much larger than the memory, so most of it is forgotten while it is read.
        let large = (0..3 << 20).map(|at: usize| (at % 97 * (1 + (at >> 20))) as u8);
        assert!(read(&packed(LARGE)).unwrap() == large.collect::<Vec<u8>>());
        assert_eq!(read(&packed(USUAL)).unwrap(), numbers());
        assert_eq!(read(&packed(OTHER)).unwrap(), numbers());
        let several = [packed(USUAL), vec![0; 8], packed(OTHER), vec![0; 4]].concat();
        assert_eq!(read(&several).unwrap(), numbers().repeat(2));
    }

    #[test]
    fn a_damaged_file_is_never_read_as_right() {
        for text in [USUAL, OTHER] {
            let right = packed(text);
            for at in 0..right.len() {
                let mut wrong = right.clone();
                wrong[at] ^= 1 << (at % 8);
                assert!(read(&wrong).is_err(), "{at}");
                assert!(read(&right[..at]).is_err(), "{at}");
            }
        }
        let behind = [packed(USUAL), vec![0; 3]].concat();
        assert!(read(&behind).is_err());
        assert!(read(&[packed(USUAL), b"more".to_vec()].concat()).is_err());
    }
}
