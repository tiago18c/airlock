//! Falcon-512 secret keys as a record keeps them, and the mending of those
//! `falcon-rust` wrote wrong.
//!
//! A secret key is four short polynomials with `f·G − g·F = q`. Its bytes
//! hold `f`, `g` and `F`; `G` is `h·F mod q`, with `h` the public key.
//! `F` gets 8 bits a coefficient, and `falcon-rust` 0.3.1 cuts a
//! coefficient that needs more without saying so. About 1 key in 1,400 has
//! one. Its bytes then read back as a key that signs nothing, in a loop that
//! never ends, or are refused, while its public key is right: an account
//! could be made and funded, and never spent from.
//!
//! What was cut is a multiple of 256, so [`mend_falcon512`] finds it again: `G` is
//! only short for the right `F`. The key is then written with another `F`
//! that fits. `(F + k·f, G + k·g)` solves the same equation for any `k`, and
//! it is the same key: the same lattice, the same public key, and the same
//! Gram-Schmidt norms, which are all the signatures' distribution depends on.
//!
//! Every key made is written this way, and every key read is checked, so
//! `falcon-rust` never signs with one that does not hold the equation.

use falcon_rust::falcon512::{self, SecretKey};
use zeroize::Zeroizing;

const N: usize = 512;
const Q: i32 = 12289;

/// Bits of a coefficient of `f` and `g`, and of `F`.
const SHORT_BITS: usize = 6;
const LONG_BITS: usize = 8;
const SECRET_LEN: usize = 1 + N * (2 * SHORT_BITS + LONG_BITS) / 8;
const PUBLIC_BITS: usize = 14;
const PUBLIC_LEN: usize = 1 + N * PUBLIC_BITS / 8;

/// The most a written coefficient of `F` can be, either way: the lowest
/// 8-bit value is not allowed.
const LONG_MAX: i32 = 127;
/// Coefficients of `F` cut in one key that are looked for. Two are already
/// about one key in millions.
const MOST_CUT: usize = 3;
/// A cut coefficient reads as at least this much, the other way: 192 was
/// written as -64. `F`'s coefficients are around 27.
const CUT_READS_AS: i32 = 64;
/// More than any coefficient of a true `G`, and far less than those of a
/// wrong one, which are spread over all of ±q/2.
const SHORT_G: i32 = 1024;

type Poly = Zeroizing<Vec<i32>>;

/// The key made from `seed`: its public key, then the secret a record
/// keeps. `None` for a key that cannot be written, which has not been seen.
pub(super) fn from_seed(seed: [u8; 32]) -> Option<(Vec<u8>, Zeroizing<Vec<u8>>)> {
    let (secret, public) = falcon512::keygen(seed);
    let public = public.to_bytes();
    let secret = mend_falcon512(&public, &Zeroizing::new(secret.to_bytes()))?;
    Some((public, secret))
}

/// The key a record keeps as `secret`, mended if it was cut. `None` when it
/// is not a key of `public`.
pub(in crate::wallets) fn falcon512_key(public: &[u8], secret: &[u8]) -> Option<SecretKey> {
    SecretKey::from_bytes(&mend_falcon512(public, secret)?).ok()
}

/// `secret` as it should have been written: itself, unless a coefficient of
/// `F` was cut. `None` when it is not a key of `public`, or cannot be mended.
pub(in crate::wallets) fn mend_falcon512(
    public: &[u8],
    secret: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    if public.len() != PUBLIC_LEN || public[0] != 9 {
        return None;
    }
    if secret.len() != SECRET_LEN || secret[0] != 0x59 {
        return None;
    }
    let h: Poly = Zeroizing::new(read_bits(&public[1..], 0, PUBLIC_BITS).collect());
    let signed = |from: usize, bits: usize| -> Poly {
        let half = 1 << (bits - 1);
        Zeroizing::new(
            read_bits(&secret[1..], from, bits)
                .map(|value| (value ^ half) - half)
                .collect(),
        )
    };
    let f = signed(0, SHORT_BITS);
    let g = signed(N * SHORT_BITS, SHORT_BITS);
    let mut long_f = signed(2 * N * SHORT_BITS, LONG_BITS);

    // `h = g / f`: this is the secret of that public key.
    let made = times_mod_q(&h, &f);
    if made.iter().zip(g.iter()).any(|(a, b)| a != b) {
        return None;
    }

    let mut long_g = times_mod_q(&h, &long_f);
    if !is_short(&long_g) && !put_back(&h, &mut long_f, &mut long_g, 0, MOST_CUT) {
        return None;
    }
    while over(&long_f) > 0 {
        long_f = shift_closer(&f, &long_f)?;
    }
    let long_g = times_mod_q(&h, &long_f);
    if !holds(&f, &g, &long_f, &long_g) {
        return None;
    }

    let mut mended = Zeroizing::new(secret.to_vec());
    let at = 1 + 2 * N * SHORT_BITS / 8;
    for (byte, value) in mended[at..].iter_mut().zip(long_f.iter()) {
        *byte = *value as i8 as u8;
    }
    Some(mended)
}

/// Add back the 256s cut from up to `left` coefficients of `F`, from
/// `from` on, so that `G` is short. `F` and `G` are left as they were when
/// there is no such few.
fn put_back(h: &Poly, long_f: &mut Poly, long_g: &mut Poly, from: usize, left: usize) -> bool {
    if left == 0 {
        return false;
    }
    for i in from..N {
        // A coefficient past 127 was written as a negative one, and the
        // other way round.
        let cut = match long_f[i] {
            value if value <= -CUT_READS_AS => 256,
            value if value >= CUT_READS_AS => -256,
            _ => continue,
        };
        let before = long_g.clone();
        long_f[i] += cut;
        for (j, value) in long_g.iter_mut().enumerate() {
            *value = balanced(*value + cut * turned(h, i, j));
        }
        if is_short(long_g) || put_back(h, long_f, long_g, i + 1, left - 1) {
            return true;
        }
        long_f[i] -= cut;
        *long_g = before;
    }
    false
}

/// `F ± xⁱ·f` for the `i` and sign that leave the least of it past what can
/// be written, when that is less than now.
fn shift_closer(f: &Poly, long_f: &Poly) -> Option<Poly> {
    (0..N)
        .flat_map(|i| [(i, 1), (i, -1)])
        .map(|(i, sign)| -> Poly {
            let shifted = long_f
                .iter()
                .enumerate()
                .map(|(j, value)| value + sign * turned(f, i, j));
            Zeroizing::new(shifted.collect())
        })
        .min_by_key(over)
        .filter(|shifted| over(shifted) < over(long_f))
}

/// How far the coefficients of `F` are past what can be written, together.
fn over(long_f: &Poly) -> i32 {
    long_f
        .iter()
        .map(|value| (value.abs() - LONG_MAX).max(0))
        .sum()
}

fn is_short(poly: &Poly) -> bool {
    poly.iter().all(|value| value.abs() < SHORT_G)
}

/// `f·G − g·F = q`, over the integers.
fn holds(f: &Poly, g: &Poly, long_f: &Poly, long_g: &Poly) -> bool {
    let left = times(f, long_g);
    let right = times(g, long_f);
    left.iter()
        .zip(right.iter())
        .enumerate()
        .all(|(i, (a, b))| a - b == if i == 0 { Q } else { 0 })
}

/// Coefficient `j` of `xⁱ·poly`, modulo `xᴺ + 1`.
fn turned(poly: &Poly, i: usize, j: usize) -> i32 {
    if j >= i {
        poly[j - i]
    } else {
        -poly[N + j - i]
    }
}

/// `a·b` modulo `xᴺ + 1`. The coefficients of one are at most `q` and the
/// other's at most 256, so a sum of 512 products fits.
fn times(a: &Poly, b: &Poly) -> Poly {
    let mut product: Poly = Zeroizing::new(vec![0; N]);
    for (i, x) in a.iter().enumerate() {
        let (low, high) = b.split_at(N - i);
        for (sum, y) in product[i..].iter_mut().zip(low) {
            *sum += x * y;
        }
        for (sum, y) in product[..i].iter_mut().zip(high) {
            *sum -= x * y;
        }
    }
    product
}

/// `a·b` modulo `xᴺ + 1` and `q`, as the values nearest zero.
fn times_mod_q(a: &Poly, b: &Poly) -> Poly {
    let mut product = times(a, b);
    product
        .iter_mut()
        .for_each(|value| *value = balanced(*value));
    product
}

fn balanced(value: i32) -> i32 {
    let value = value.rem_euclid(Q);
    if value > Q / 2 {
        value - Q
    } else {
        value
    }
}

/// `N` values of `bits` bits from `bytes`, high bit first, from bit `from`.
fn read_bits(bytes: &[u8], from: usize, bits: usize) -> impl Iterator<Item = i32> + '_ {
    (0..N).map(move |i| {
        (0..bits).fold(0, |value, j| {
            let at = from + i * bits + j;
            value << 1 | i32::from(bytes[at / 8] >> (7 - at % 8) & 1)
        })
    })
}

#[cfg(test)]
#[path = "falcon_tests.rs"]
mod tests;
