//! The lines on the wire, as `firmware/PROTOCOL.md` describes them: words and numbers with spaces between
//! them, then `*` and a checksum.

/// Version of the protocol, the first number of the board's answer to `hello`.
pub const VERSION: u32 = 1;

/// The longest line the board can take, without the line end.
pub const LONGEST: usize = 95;

/// Stands for "no limit", because not every chip can read the word infinity.
pub const HUGE: f64 = 1e30;

/// CRC-16 with polynomial 0x1021 and start 0xFFFF. The shifts are a known short form without a table.
pub fn crc(text: &str) -> u16 {
    text.bytes().fold(0xFFFF_u16, |crc, byte| {
        let mut c = crc.rotate_left(8) ^ byte as u16;
        c ^= (c & 0xFF) >> 4;
        c ^= c << 12;
        c ^ ((c & 0xFF) << 5)
    })
}

/// A line with its checksum and line end.
pub fn seal(body: &str) -> String {
    format!("{body}*{:04X}\n", crc(body))
}

/// Data lines come often, so they carry only the lower half of the checksum.
pub fn seal_data(body: &str) -> String {
    format!("{body}*{:02X}\n", crc(body) & 0xFF)
}

#[derive(Debug, PartialEq)]
pub enum Line<'a> {
    Words(&'a str),
    Data(&'a str),
}

/// What a line says, or `None` when it is damaged or not from us.
pub fn unseal(line: &str) -> Option<Line<'_>> {
    let (body, sum) = line.rsplit_once('*')?;
    if !sum.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)) {
        return None;
    }
    let given = u16::from_str_radix(sum, 16).ok()?;
    match sum.len() {
        4 if given == crc(body) => Some(Line::Words(body)),
        2 if given == crc(body) & 0xFF && body.starts_with(|c: char| c.is_ascii_digit()) => Some(Line::Data(body)),
        _ => None,
    }
}

/// The shortest text that a board with `float` reads as the same number.
pub fn num(x: f64) -> String {
    let x = x.clamp(-HUGE, HUGE) as f32;
    let size = x.abs();
    if size == 0.0 {
        "0".into()
    } else if (1e-3..1e7).contains(&size) {
        format!("{x}")
    } else {
        format!("{x:e}")
    }
}

/// The other way round: huge numbers mean that there is no limit.
pub fn limit(x: f64) -> f64 {
    if x.abs() >= 0.999 * HUGE { x.signum() * f64::INFINITY } else { x }
}

/// Bits of the switching test: a shift register of 16 bits that repeats after 65535.
#[derive(Clone, Debug)]
pub struct Bits(u16);

impl Bits {
    pub fn new() -> Bits {
        Bits(0xACE1)
    }

    pub fn next(&mut self) -> bool {
        let bit = self.0 & 1 == 1;
        self.0 >>= 1;
        if bit {
            self.0 ^= 0xB400;
        }
        bit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_is_the_common_one() {
        // The check value every table of CRCs lists for CRC-16 with this start.
        assert_eq!(crc("123456789"), 0x29B1);
        assert_eq!(crc(""), 0xFFFF);
    }

    #[test]
    fn sealed_lines_open_and_damaged_ones_do_not() {
        let line = seal("12 limits -6 6.5");
        assert_eq!(unseal(line.trim_end()), Some(Line::Words("12 limits -6 6.5")));
        let data = seal_data("5000 0 1.25 -3");
        assert_eq!(unseal(data.trim_end()), Some(Line::Data("5000 0 1.25 -3")));
        // Every single wrong bit, every missing character.
        for line in [line.trim_end(), data.trim_end()] {
            for i in 0..line.len() {
                for bit in 0..7 {
                    let mut b = line.as_bytes().to_vec();
                    b[i] ^= 1 << bit;
                    let text = String::from_utf8(b).unwrap();
                    assert_eq!(unseal(&text), None, "{text}");
                }
                let mut short = line.to_string();
                short.remove(i);
                assert_eq!(unseal(&short), None, "{short}");
            }
        }
        for nonsense in ["", "*", "hello", "hello*", "hello*12345", "ok 1*+123", "* 1*2"] {
            assert_eq!(unseal(nonsense), None, "{nonsense}");
        }
    }

    #[test]
    fn numbers_survive_as_float() {
        for x in [0.0, -0.0, 1.0, -12.0, 0.1, 1.0 / 3.0, 1.2345678e-9, -9.87654321e8, 0.00099999, 1e30, f64::INFINITY] {
            let text = num(x);
            assert_eq!(text.parse::<f32>().unwrap(), x.min(1e30) as f32, "{text}");
            assert!(text.len() <= 14, "{text}");
        }
        assert_eq!(num(5000.0), "5000");
        assert_eq!(limit(num(f64::NEG_INFINITY).parse().unwrap()), f64::NEG_INFINITY);
        assert_eq!(limit(12.0), 12.0);
    }

    #[test]
    fn bits_are_balanced_and_repeat_late() {
        let mut b = Bits::new();
        let ones = (0..65535).filter(|_| b.next()).count();
        assert_eq!(ones, 32768);
        assert_eq!(b.0, 0xACE1);
        let mut b = Bits::new();
        let first: Vec<bool> = (0..8).map(|_| b.next()).collect();
        assert_eq!(first, [true, false, false, false, false, true, true, true]);
    }
}
