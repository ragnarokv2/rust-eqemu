//! zlib level 1 in one shot, byte for byte what zlib-rs writes (its `deflate_quick`: one static Huffman
//! block, one probe of the last position with the same 4 byte hash). zlib-rs zeroes its 128 KB hash table
//! for every packet, 15% of a crowded zone's CPU; here only the entries a packet used are cleared.

use std::cell::RefCell;

/// Inputs up to this length; a datagram body is under `MAX_PACKET_SIZE`. Longer ones would need zlib's
/// sliding window, so the caller gives them to zlib.
pub(crate) const MAX_INPUT: usize = 4096;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// DEFLATE's bit stream: the low bit goes first.
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.acc |= u64::from(v) << self.n;
        self.n += n;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// A Huffman code goes most significant bit first.
    fn code(&mut self, c: u32, n: u32) {
        self.put(c.reverse_bits() >> (32 - n), n);
    }

    /// A literal or length symbol of the static tree (RFC 1951, 3.2.6).
    fn sym(&mut self, s: u32) {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xc0 + s - 280, 8),
        }
    }
}

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn hash(word: u32) -> usize {
    (word.wrapping_mul(2_654_435_761) >> 16) as usize
}

fn adler32(b: &[u8]) -> u32 {
    let (mut s1, mut s2) = (1u32, 0u32);
    // 5552: the most bytes before s2 can overflow (zlib's NMAX)
    for chunk in b.chunks(5552) {
        for &x in chunk {
            s1 += u32::from(x);
            s2 += s1;
        }
        s1 %= 65521;
        s2 %= 65521;
    }
    s2 << 16 | s1
}

/// The zlib stream of `input` (at most [`MAX_INPUT`] bytes).
pub(crate) fn deflate(input: &[u8]) -> Vec<u8> {
    thread_local! {
        // the last position of each hash; all zero between calls
        static HEAD: RefCell<Box<[u16]>> = RefCell::new(vec![0; 1 << 16].into_boxed_slice());
    }
    debug_assert!(input.len() <= MAX_INPUT);
    let n = input.len();
    let mut b = Bits {
        out: Vec::with_capacity(n + n / 8 + 16),
        acc: 0,
        n: 0,
    };
    // zlib header: deflate, 32 KB window, fastest level
    b.out.extend([0x78, 0x01]);
    // the last block, of the static trees
    b.put(0b011, 3);
    HEAD.with(|h| {
        let mut head = h.borrow_mut();
        let mut at = 0;
        while at < n {
            if n - at >= 4 {
                let w = word(input, at);
                // an empty entry reads as position 0, as zlib's does
                let slot = &mut head[hash(w)];
                let from = usize::from(*slot);
                *slot = at as u16;
                if from < at && word(input, from) == w {
                    let max = (n - at).min(258);
                    let len = 4 + input[at + 4..at + max]
                        .iter()
                        .zip(&input[from + 4..])
                        .take_while(|(a, b)| a == b)
                        .count();
                    let l = LEN_BASE.partition_point(|&x| usize::from(x) <= len) - 1;
                    b.sym(257 + l as u32);
                    b.put((len - usize::from(LEN_BASE[l])) as u32, LEN_EXTRA[l].into());
                    let dist = at - from;
                    let d = DIST_BASE.partition_point(|&x| usize::from(x) <= dist) - 1;
                    b.code(d as u32, 5);
                    b.put(
                        (dist - usize::from(DIST_BASE[d])) as u32,
                        DIST_EXTRA[d].into(),
                    );
                    // the positions inside a match are not remembered
                    at += len;
                    continue;
                }
            }
            b.sym(input[at].into());
            at += 1;
        }
        for i in 0..n.saturating_sub(3) {
            head[hash(word(input, i))] = 0;
        }
    });
    // end of block, then up to the byte
    b.sym(256);
    b.put(0, (8 - b.n) % 8);
    b.out.extend(adler32(input).to_be_bytes());
    b.out
}
