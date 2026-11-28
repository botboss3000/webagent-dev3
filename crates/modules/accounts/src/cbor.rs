//! A bounded reader for the CBOR subset WebAuthn uses (attestation objects and COSE keys).
//!
//! Only definite-length items of major types 0-5 are read: unsigned and negative integers that
//! fit an `i64`, byte strings, UTF-8 text strings, arrays and maps. Tags, floats, simple values,
//! indefinite lengths and duplicate map keys are refused. Input is at most [`MAX_INPUT`] bytes
//! and nesting at most [`MAX_DEPTH`] levels, and no length read from the input is trusted for an
//! allocation before the bytes are known to be there, so hostile input fails fast and never
//! panics.
use anyhow::{bail, ensure, Result};

/// Largest input the reader accepts.
pub(crate) const MAX_INPUT: usize = 4096;
/// Deepest nesting of arrays and maps (the top item is level 1).
const MAX_DEPTH: usize = 4;

/// One decoded item.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cbor {
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
}

impl Cbor {
    /// The value under integer key `key` of a map.
    pub(crate) fn int_key(&self, key: i64) -> Option<&Cbor> {
        self.entry(&Cbor::Int(key))
    }

    /// The value under text key `key` of a map.
    pub(crate) fn text_key(&self, key: &str) -> Option<&Cbor> {
        self.entry(&Cbor::Text(key.to_owned()))
    }

    fn entry(&self, key: &Cbor) -> Option<&Cbor> {
        match self {
            Cbor::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn as_int(&self) -> Option<i64> {
        match self {
            Cbor::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Cbor::Bytes(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Cbor::Text(value) => Some(value),
            _ => None,
        }
    }
}

/// Decode exactly one item that fills all of `input`.
pub(crate) fn decode(input: &[u8]) -> Result<Cbor> {
    let (value, used) = decode_prefix(input)?;
    ensure!(used == input.len(), "invalid CBOR: trailing bytes");
    Ok(value)
}

/// Decode one item at the start of `input`; returns it and the bytes it used.
pub(crate) fn decode_prefix(input: &[u8]) -> Result<(Cbor, usize)> {
    ensure!(input.len() <= MAX_INPUT, "invalid CBOR: input too long");
    let mut reader = Reader { input, at: 0 };
    let value = reader.item(1)?;
    Ok((value, reader.at))
}

struct Reader<'a> {
    input: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8]> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.input.len());
        let Some(end) = end else {
            bail!("invalid CBOR: truncated");
        };
        let bytes = &self.input[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    /// The argument of a head whose low five bits are `info`.
    fn argument(&mut self, info: u8) -> Result<u64> {
        Ok(match info {
            0..=23 => u64::from(info),
            24 => u64::from(self.take(1)?[0]),
            25 => u64::from(u16::from_be_bytes(self.take(2)?.try_into()?)),
            26 => u64::from(u32::from_be_bytes(self.take(4)?.try_into()?)),
            27 => u64::from_be_bytes(self.take(8)?.try_into()?),
            _ => bail!("invalid CBOR: indefinite or reserved length"),
        })
    }

    /// A length that cannot exceed the bytes left (each element needs at least one byte).
    fn length(&mut self, info: u8) -> Result<usize> {
        let length = usize::try_from(self.argument(info)?)?;
        ensure!(
            length <= self.input.len() - self.at,
            "invalid CBOR: length past the end"
        );
        Ok(length)
    }

    fn item(&mut self, depth: usize) -> Result<Cbor> {
        ensure!(depth <= MAX_DEPTH, "invalid CBOR: nested too deep");
        let head = self.take(1)?[0];
        let (major, info) = (head >> 5, head & 0x1f);
        Ok(match major {
            0 => Cbor::Int(i64::try_from(self.argument(info)?)?),
            1 => Cbor::Int(-1 - i64::try_from(self.argument(info)?)?),
            2 => {
                let length = self.length(info)?;
                Cbor::Bytes(self.take(length)?.to_vec())
            }
            3 => {
                let length = self.length(info)?;
                Cbor::Text(String::from_utf8(self.take(length)?.to_vec())?)
            }
            4 => {
                let length = self.length(info)?;
                let mut items = Vec::with_capacity(length);
                for _ in 0..length {
                    items.push(self.item(depth + 1)?);
                }
                Cbor::Array(items)
            }
            5 => {
                let length = self.length(info)?;
                let mut entries: Vec<(Cbor, Cbor)> = Vec::with_capacity(length);
                for _ in 0..length {
                    let key = self.item(depth + 1)?;
                    ensure!(
                        matches!(key, Cbor::Int(_) | Cbor::Text(_)),
                        "invalid CBOR: map key type"
                    );
                    ensure!(
                        entries.iter().all(|(seen, _)| *seen != key),
                        "invalid CBOR: duplicate map key"
                    );
                    let value = self.item(depth + 1)?;
                    entries.push((key, value));
                }
                Cbor::Map(entries)
            }
            _ => bail!("invalid CBOR: unsupported type"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_webauthn_subset() {
        // {"fmt": "none", "attStmt": {}, "authData": h'0102', -7: [1, -257]}
        let input = [
            0xa4, 0x63, b'f', b'm', b't', 0x64, b'n', b'o', b'n', b'e', 0x67, b'a', b't', b't',
            b'S', b't', b'm', b't', 0xa0, 0x68, b'a', b'u', b't', b'h', b'D', b'a', b't', b'a',
            0x42, 1, 2, 0x26, 0x82, 0x01, 0x39, 0x01, 0x00,
        ];
        let value = decode(&input).unwrap();
        assert_eq!(value.text_key("fmt").and_then(Cbor::as_text), Some("none"));
        assert_eq!(value.text_key("attStmt"), Some(&Cbor::Map(vec![])));
        assert_eq!(
            value.text_key("authData").and_then(Cbor::as_bytes),
            Some(&[1u8, 2][..])
        );
        assert_eq!(
            value.int_key(-7),
            Some(&Cbor::Array(vec![Cbor::Int(1), Cbor::Int(-257)]))
        );
    }

    #[test]
    fn decode_prefix_reports_the_bytes_used() {
        let (value, used) = decode_prefix(&[0x18, 0x64, 0xff, 0xff]).unwrap();
        assert_eq!((value, used), (Cbor::Int(100), 2));
        assert!(decode(&[0x18, 0x64, 0xff]).is_err(), "trailing bytes");
    }

    #[test]
    fn truncated_deep_long_and_unsupported_input_is_refused() {
        let refused: [&[u8]; 12] = [
            &[],                             // nothing
            &[0x18],                         // argument missing
            &[0x43, 1, 2],                   // byte string shorter than its length
            &[0x82, 0x01],                   // array missing an element
            &[0xa1, 0x01],                   // map missing a value
            &[0x81, 0x81, 0x81, 0x81, 0x00], // five levels deep
            &[0x5f, 0x41, 0x00, 0xff],       // indefinite length
            &[0xc0, 0x00],                   // tag
            &[0xf5],                         // simple value (true)
            &[0xf9, 0x3c, 0x00],             // float
            &[0xa2, 0x01, 0x00, 0x01, 0x00], // duplicate key
            &[0x62, 0xff, 0xfe],             // text that is not UTF-8
        ];
        for input in refused {
            assert!(decode(input).is_err(), "{input:02x?}");
        }
        // A length claiming more than the input holds never allocates it.
        assert!(decode(&[0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(decode(&[0x1b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(decode(&[0x40; MAX_INPUT + 1]).is_err(), "too long");
        assert!(decode(&[0x81, 0x81, 0x81, 0x00]).is_ok(), "four levels");
    }

    #[test]
    fn generated_and_mutated_input_never_panics() {
        // A fixed xorshift sequence: the same inputs on every run.
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..20_000 {
            let length = usize::try_from(next() % 64).unwrap();
            let input: Vec<u8> = (0..length).map(|_| next().to_le_bytes()[0]).collect();
            let _ = decode(&input);
            let _ = decode_prefix(&input);
        }
        // Every one-byte change of a valid item.
        let valid = [0xa3u8, 0x01, 0x02, 0x03, 0x26, 0x20, 0x58, 0x02, 0xaa, 0xbb];
        for at in 0..valid.len() {
            for byte in 0..=255u8 {
                let mut input = valid;
                input[at] = byte;
                let _ = decode(&input);
            }
        }
    }
}
