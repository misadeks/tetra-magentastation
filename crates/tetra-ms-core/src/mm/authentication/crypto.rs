//! TAA1 primitives from TS 104 053-3 V1.1.1, clauses 5.2, 5.4.2, 5.6, 5.7 and 6.
//! HURDLE-II implementation adapted from David Harcus's Apache-2.0 tetra-security,
//! revision 5000f1303daefc54f80f9801bdb1a255f94aa131. Table access is fixed-work.

use subtle::{ConditionallySelectable, ConstantTimeEq};
use zeroize::{Zeroize, Zeroizing};

pub struct Key([u8; 16]);

impl Key {
    pub fn new(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub fn take(bytes: &mut [u8; 16]) -> Self {
        let key = Self(*bytes);
        bytes.zeroize();
        key
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[rustfmt::skip]
const S: [u8; 256] = [
    0xf4,0x65,0x01,0x00,0xba,0x7a,0xa7,0x47,0x98,0xdd,0x9d,0xad,0x96,0x5d,0xaa,0x3d,
    0x58,0xc0,0x72,0xd8,0x66,0x4c,0x3e,0xe0,0x80,0x55,0xde,0x90,0x2a,0x4b,0x83,0xa0,
    0x51,0x39,0xed,0x6c,0x8a,0x2c,0x56,0x60,0x4a,0x1f,0xd0,0x70,0x6e,0x33,0x8b,0x26,
    0x2e,0x6f,0x89,0x48,0x5e,0x40,0xc3,0xa4,0xa9,0xcf,0x22,0x50,0xe1,0x15,0x0c,0xab,
    0xd5,0xf8,0x5f,0x36,0x04,0xa6,0x4e,0x92,0x1e,0x2b,0x88,0x30,0x93,0x45,0x67,0x16,
    0x8c,0x68,0x23,0x38,0x61,0x25,0x1a,0x81,0x63,0xcb,0xc1,0x13,0x41,0x37,0x0e,0x97,
    0x5b,0xca,0x57,0x24,0x4d,0x17,0xc4,0xb9,0xb3,0xef,0x8d,0x52,0x32,0x2f,0xec,0x20,
    0xd9,0x11,0xd1,0x28,0x79,0xda,0xfb,0xe9,0xbb,0x06,0x77,0xdb,0xfc,0xfe,0xcd,0x84,
    0x1d,0xa1,0x54,0x1b,0xb0,0xe4,0xcc,0x7c,0x2d,0x27,0x31,0x49,0xf5,0x02,0x69,0x53,
    0x4f,0x44,0xdf,0x18,0x5c,0x0f,0xbc,0x9b,0x94,0xbd,0xdc,0x0b,0xa2,0xc7,0x09,0xac,
    0xc6,0x9f,0x82,0x1c,0x05,0x46,0xc2,0x34,0x3c,0x0d,0x3b,0xce,0xb7,0xbe,0x08,0x9c,
    0x6b,0xee,0xe5,0x87,0xaf,0xbf,0xf2,0xeb,0x7b,0x07,0x64,0xc5,0xb6,0xae,0x9a,0x95,
    0x35,0xa5,0x59,0x12,0x9e,0xa3,0xb8,0x8e,0x5a,0xf7,0x62,0xd2,0x3a,0xa8,0x7d,0x85,
    0xf6,0xc8,0x71,0x29,0xd6,0xd7,0x43,0xf9,0x78,0x76,0x73,0x10,0x91,0x19,0x0a,0x99,
    0xf0,0xe6,0x3f,0x14,0xf1,0xe2,0xb1,0x86,0xb4,0xf3,0x74,0xfa,0x6a,0xb2,0x21,0x6d,
    0xea,0xb5,0xe7,0xe3,0xc9,0xd3,0x8f,0x03,0x75,0xe8,0xd4,0x42,0xfd,0x7e,0xff,0x7f,
];
const D: [u8; 16] = [
    0x3c, 0xa7, 0xec, 0x25, 0x79, 0x57, 0xdf, 0xc0, 0x38, 0x0a, 0x33, 0x1e, 0xf3, 0x8c, 0xf4, 0xf7,
];
const ROTATIONS: [usize; 16] = [5, 5, 5, 5, 3, 7, 5, 5, 5, 5, 7, 3, 5, 5, 5, 5];
const EXPANSION: [usize; 12] = [0, 1, 2, 3, 0, 2, 1, 3, 2, 0, 3, 1];

struct Hurdle {
    keys: [[u8; 12]; 16],
}

impl Drop for Hurdle {
    fn drop(&mut self) {
        self.keys.zeroize();
    }
}

impl Hurdle {
    fn new(key: &[u8; 16]) -> Self {
        let mut q = Zeroizing::new(*key);
        q.reverse();
        let mut keys = [[0; 12]; 16];
        for (round, rotation) in ROTATIONS.iter().enumerate() {
            keys[round].copy_from_slice(&q[..12]);
            q.rotate_right(*rotation);
            for (position, byte) in q.iter_mut().enumerate() {
                *byte ^= D[15 - position];
            }
        }
        Self { keys }
    }

    fn substitute(input: u8) -> u8 {
        let mut result = 0;
        for (index, value) in S.iter().enumerate() {
            result = u8::conditional_select(&result, value, input.ct_eq(&(index as u8)));
        }
        result
    }

    fn f(input: [u8; 4], key: &[u8; 12]) -> [u8; 4] {
        let mut t = Zeroizing::new([0u8; 12]);
        let mut previous = 0;
        for position in 0..12 {
            t[position] = Self::substitute(input[EXPANSION[position]].wrapping_add(key[position]) ^ previous);
            previous = t[position];
        }
        let mut output = [0; 4];
        for (bit, byte) in output.iter_mut().enumerate() {
            for source in 0..8 {
                *byte |= ((t[source + 4] >> bit) & 1) << source;
            }
        }
        output
    }

    fn encrypt(&self, block: &[u8; 8]) -> [u8; 8] {
        let mut left = Zeroizing::new([block[3], block[2], block[1], block[0]]);
        let mut right = Zeroizing::new([block[7], block[6], block[5], block[4]]);
        for key in &self.keys {
            let mut next = Zeroizing::new(Self::f(*right, key));
            for index in 0..4 {
                next[index] ^= left[index];
            }
            *left = *right;
            *right = *next;
        }
        [right[3], right[2], right[1], right[0], left[3], left[2], left[1], left[0]]
    }
}

fn expand(seed: &[u8; 10]) -> [u8; 16] {
    let mut output = [0; 16];
    for pair in 0..5 {
        output[pair * 3] = seed[pair * 2];
        output[pair * 3 + 1] = seed[pair * 2 + 1];
        output[pair * 3 + 2] = seed[pair * 2] ^ seed[pair * 2 + 1];
        output[15] = output[15].wrapping_add(output[pair * 3 + 2]);
    }
    output
}

fn block_pair(key: &[u8; 16], input: &[u8; 16]) -> [u8; 16] {
    let cipher = Hurdle::new(key);
    let mut block = Zeroizing::new([0; 8]);
    block.copy_from_slice(&input[..8]);
    let first = Zeroizing::new(cipher.encrypt(&block));
    for index in 0..8 {
        block[index] = input[index + 8] ^ first[index];
    }
    let second = Zeroizing::new(cipher.encrypt(&block));
    let mut output = [0; 16];
    output[..8].copy_from_slice(&*first);
    output[8..].copy_from_slice(&*second);
    output
}

pub(super) fn response(key: &Key, seed: &[u8; 10], challenge: &[u8; 10], infrastructure: bool) -> [u8; 4] {
    let mut input = *seed;
    if infrastructure {
        input.reverse();
    }
    let session = Zeroizing::new(block_pair(&key.0, &expand(&input)));
    let result = Zeroizing::new(block_pair(&session, &expand(challenge)));
    [result[0] ^ result[3], result[6], result[9], result[12] ^ result[15]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex<const N: usize>(text: &str) -> [u8; N] {
        let mut output = [0; N];
        for (index, byte) in output.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
        }
        output
    }

    #[test]
    fn published_reference_vectors_match() {
        let cipher = Hurdle::new(&hex("abcdef12c001f00ddeadbeefcafebabe"));
        assert_eq!(cipher.encrypt(&hex("cafebabedeadbeef")), hex::<8>("4bf15508812e06f0"));
        let key = Key::new(hex("c62e22850340bceb5552222860173d7e"));
        let seed = hex("565a72d63cceed0b6f30");
        assert_eq!(block_pair(&key.0, &expand(&seed)), hex::<16>("77bc47f65c87c1e749b74fdea6b54661"));
        let session = hex("77bc47f65c87c1e749b74fdea6b54661");
        let result = block_pair(&session, &expand(&seed));
        assert_eq!(
            [result[0] ^ result[3], result[6], result[9], result[12] ^ result[15]],
            hex::<4>("6484e85e")
        );
        assert_eq!(
            [
                result[1], result[2], result[4], result[5], result[7], result[8], result[10], result[11], result[13], result[14]
            ],
            hex::<10>("d6fc1a70bf5987eb32e3")
        );
        let mut reversed = seed;
        reversed.reverse();
        assert_eq!(
            block_pair(&key.0, &expand(&reversed)),
            hex::<16>("fcfaf45592dfc65d8a1f5c45dca293da")
        );
    }
}
