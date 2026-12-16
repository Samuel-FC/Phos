//! AMF0, the value format of RTMP's commands and metadata.

use thiserror::Error;

/// One AMF0 value (the kinds RTMP servers send and this crate writes).
#[derive(Clone, Debug, PartialEq)]
pub enum Amf {
    Number(f64),
    Bool(bool),
    String(String),
    Object(Vec<(String, Amf)>),
    Null,
    Undefined,
    /// An associative array ("ECMA array"): metadata is written as one.
    EcmaArray(Vec<(String, Amf)>),
    StrictArray(Vec<Amf>),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AmfError {
    #[error("the AMF0 data ends early")]
    Short,
    #[error("unknown AMF0 marker {0:#04x}")]
    Marker(u8),
}

const NUMBER: u8 = 0x00;
const BOOL: u8 = 0x01;
const STRING: u8 = 0x02;
const OBJECT: u8 = 0x03;
const NULL: u8 = 0x05;
const UNDEFINED: u8 = 0x06;
const ECMA_ARRAY: u8 = 0x08;
const OBJECT_END: u8 = 0x09;
const STRICT_ARRAY: u8 = 0x0A;
const DATE: u8 = 0x0B;
const LONG_STRING: u8 = 0x0C;

impl Amf {
    pub fn str(s: &str) -> Self {
        Self::String(s.to_owned())
    }

    /// Appends the value's bytes to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Number(n) => {
                out.push(NUMBER);
                out.extend_from_slice(&n.to_be_bytes());
            }
            Self::Bool(b) => {
                out.push(BOOL);
                out.push(u8::from(*b));
            }
            Self::String(s) => match u16::try_from(s.len()) {
                Ok(len) => {
                    out.push(STRING);
                    out.extend_from_slice(&len.to_be_bytes());
                    out.extend_from_slice(s.as_bytes());
                }
                Err(_) => {
                    out.push(LONG_STRING);
                    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
                    out.extend_from_slice(s.as_bytes());
                }
            },
            Self::Object(pairs) => {
                out.push(OBJECT);
                encode_pairs(pairs, out);
            }
            Self::Null => out.push(NULL),
            Self::Undefined => out.push(UNDEFINED),
            Self::EcmaArray(pairs) => {
                out.push(ECMA_ARRAY);
                out.extend_from_slice(&(pairs.len() as u32).to_be_bytes());
                encode_pairs(pairs, out);
            }
            Self::StrictArray(values) => {
                out.push(STRICT_ARRAY);
                out.extend_from_slice(&(values.len() as u32).to_be_bytes());
                for value in values {
                    value.encode(out);
                }
            }
        }
    }

    /// Every value in `data`, one after the other.
    pub fn decode_all(mut data: &[u8]) -> Result<Vec<Self>, AmfError> {
        let mut values = Vec::new();
        while !data.is_empty() {
            values.push(Self::decode(&mut data)?);
        }
        Ok(values)
    }

    fn decode(data: &mut &[u8]) -> Result<Self, AmfError> {
        let marker = take(data, 1)?[0];
        Ok(match marker {
            NUMBER => Self::Number(f64::from_be_bytes(array(take(data, 8)?))),
            BOOL => Self::Bool(take(data, 1)?[0] != 0),
            STRING => {
                let len = u16::from_be_bytes(array(take(data, 2)?));
                Self::String(text(take(data, usize::from(len))?))
            }
            LONG_STRING => {
                let len = u32::from_be_bytes(array(take(data, 4)?));
                Self::String(text(take(data, len as usize)?))
            }
            OBJECT => Self::Object(decode_pairs(data)?),
            NULL => Self::Null,
            UNDEFINED => Self::Undefined,
            ECMA_ARRAY => {
                take(data, 4)?;
                Self::EcmaArray(decode_pairs(data)?)
            }
            STRICT_ARRAY => {
                let count = u32::from_be_bytes(array(take(data, 4)?));
                let mut values = Vec::new();
                for _ in 0..count {
                    values.push(Self::decode(data)?);
                }
                Self::StrictArray(values)
            }
            DATE => {
                let ms = f64::from_be_bytes(array(take(data, 8)?));
                take(data, 2)?;
                Self::Number(ms)
            }
            other => return Err(AmfError::Marker(other)),
        })
    }

    /// A property of an object or array.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(pairs) | Self::EcmaArray(pairs) => {
                pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
            }
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }
}

fn encode_pairs(pairs: &[(String, Amf)], out: &mut Vec<u8>) {
    for (key, value) in pairs {
        let key = &key.as_bytes()[..key.len().min(usize::from(u16::MAX))];
        out.extend_from_slice(&(key.len() as u16).to_be_bytes());
        out.extend_from_slice(key);
        value.encode(out);
    }
    out.extend_from_slice(&[0, 0, OBJECT_END]);
}

fn decode_pairs(data: &mut &[u8]) -> Result<Vec<(String, Amf)>, AmfError> {
    let mut pairs = Vec::new();
    loop {
        let len = u16::from_be_bytes(array(take(data, 2)?));
        if len == 0 {
            // An empty key, then the end marker.
            if data.first() == Some(&OBJECT_END) {
                take(data, 1)?;
                return Ok(pairs);
            }
        }
        let key = text(take(data, usize::from(len))?);
        let value = Amf::decode(data)?;
        pairs.push((key, value));
    }
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8], AmfError> {
    if data.len() < n {
        return Err(AmfError::Short);
    }
    let (head, rest) = data.split_at(n);
    *data = rest;
    Ok(head)
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&bytes[..N]);
    out
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_go_out_and_back() {
        let values = vec![
            Amf::str("connect"),
            Amf::Number(1.0),
            Amf::Object(vec![
                ("app".into(), Amf::str("live2")),
                ("fpad".into(), Amf::Bool(false)),
            ]),
            Amf::Null,
            Amf::EcmaArray(vec![("width".into(), Amf::Number(1920.0))]),
            Amf::StrictArray(vec![Amf::Number(2.0), Amf::Undefined]),
        ];
        let mut bytes = Vec::new();
        for value in &values {
            value.encode(&mut bytes);
        }
        assert_eq!(Amf::decode_all(&bytes), Ok(values.clone()));
        assert_eq!(values[2].get("app").and_then(Amf::as_str), Some("live2"));
        assert_eq!(
            Amf::decode_all(&bytes[..bytes.len() - 1]),
            Err(AmfError::Short)
        );
        // "connect" as a server writes it.
        assert_eq!(
            &bytes[..10],
            [0x02, 0x00, 0x07, b'c', b'o', b'n', b'n', b'e', b'c', b't']
        );
    }
}
