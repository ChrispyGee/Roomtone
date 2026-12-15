//! The Cast v2 wire format: a `CastMessage` (a small protobuf) behind a 4-byte big-endian length.
//!
//! Only what Roomtone sends and reads is here, written by hand from the public description of
//! the message (field numbers: protocol_version 1, source_id 2, destination_id 3, namespace 4,
//! payload_type 5, payload_utf8 6, payload_binary 7), so there is no protobuf library to carry.
//! Binary payloads (the device-authentication reply) are kept as bytes and otherwise ignored.

use std::io::{self, Read, Write};

/// The longest message accepted. Cast devices send far less; this stops a bad peer from making
/// us allocate without limit.
pub const MAX_MESSAGE: usize = 1 << 20;

/// One Cast message. Payloads Roomtone uses are JSON text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CastMessage {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    /// The JSON text of a string payload.
    pub text: Option<String>,
    /// A binary payload, if that is what came.
    pub binary: Option<Vec<u8>>,
}

impl CastMessage {
    pub fn json(source: &str, destination: &str, namespace: &str, payload: &serde_json::Value) -> CastMessage {
        CastMessage { source: source.into(), destination: destination.into(), namespace: namespace.into(), text: Some(payload.to_string()), binary: None }
    }

    /// The payload parsed as JSON (`None` for a binary payload or text that isn't JSON).
    pub fn payload(&self) -> Option<serde_json::Value> {
        serde_json::from_str(self.text.as_deref()?).ok()
    }
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_bytes(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    put_varint(out, (field as u64) << 3 | 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// The protobuf bytes of a message (without the length in front).
pub fn encode(m: &CastMessage) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + m.text.as_ref().map_or(0, |t| t.len()));
    put_varint(&mut out, 1 << 3); // protocol_version = CASTV2_1_0 (0)
    put_varint(&mut out, 0);
    put_bytes(&mut out, 2, m.source.as_bytes());
    put_bytes(&mut out, 3, m.destination.as_bytes());
    put_bytes(&mut out, 4, m.namespace.as_bytes());
    match (&m.text, &m.binary) {
        (_, Some(bin)) => {
            put_varint(&mut out, 5 << 3);
            put_varint(&mut out, 1); // BINARY
            put_bytes(&mut out, 7, bin);
        }
        (text, None) => {
            put_varint(&mut out, 5 << 3);
            put_varint(&mut out, 0); // STRING
            put_bytes(&mut out, 6, text.as_deref().unwrap_or("").as_bytes());
        }
    }
    out
}

fn get_varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        v |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Read a message from its protobuf bytes. Unknown fields are skipped; `None` for anything cut
/// short or malformed.
pub fn decode(b: &[u8]) -> Option<CastMessage> {
    let mut m = CastMessage::default();
    let mut at = 0;
    while at < b.len() {
        let key = get_varint(b, &mut at)?;
        let (field, wire) = (key >> 3, key & 7);
        match wire {
            0 => {
                get_varint(b, &mut at)?;
            }
            1 => at = at.checked_add(8).filter(|&e| e <= b.len())?,
            5 => at = at.checked_add(4).filter(|&e| e <= b.len())?,
            2 => {
                let len = usize::try_from(get_varint(b, &mut at)?).ok()?;
                let end = at.checked_add(len).filter(|&e| e <= b.len())?;
                let bytes = &b[at..end];
                at = end;
                match field {
                    2 => m.source = String::from_utf8(bytes.to_vec()).ok()?,
                    3 => m.destination = String::from_utf8(bytes.to_vec()).ok()?,
                    4 => m.namespace = String::from_utf8(bytes.to_vec()).ok()?,
                    6 => m.text = Some(String::from_utf8(bytes.to_vec()).ok()?),
                    7 => m.binary = Some(bytes.to_vec()),
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    Some(m)
}

/// Write a message with its length in front.
pub fn write_frame(w: &mut impl Write, m: &CastMessage) -> io::Result<()> {
    let body = encode(m);
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
    frame.extend_from_slice(&body);
    w.write_all(&frame)?;
    w.flush()
}

/// Read one whole message, waiting for it (blocking reader).
pub fn read_frame(r: &mut impl Read) -> io::Result<CastMessage> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too long"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    decode(&body).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad message"))
}

/// Take the first whole message off the front of `buf` (which a reader fills in pieces).
/// `Ok(None)` while more bytes are needed.
pub fn take_frame(buf: &mut Vec<u8>) -> io::Result<Option<CastMessage>> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too long"));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let m = decode(&buf[4..4 + len]).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad message"))?;
    buf.drain(..4 + len);
    Ok(Some(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_message_survives_the_round_trip() {
        let m = CastMessage::json("sender-0", "receiver-0", "urn:x-cast:com.google.cast.receiver", &json!({"type": "GET_STATUS", "requestId": 7}));
        assert_eq!(decode(&encode(&m)).unwrap(), m);
        assert_eq!(m.payload().unwrap()["requestId"], 7);
    }

    #[test]
    fn the_bytes_are_what_the_format_says() {
        let m = CastMessage { source: "a".into(), destination: "b".into(), namespace: "n".into(), text: Some("{}".into()), binary: None };
        // protocol_version 0, source, destination, namespace, payload_type STRING, payload_utf8.
        assert_eq!(encode(&m), [0x08, 0, 0x12, 1, b'a', 0x1a, 1, b'b', 0x22, 1, b'n', 0x28, 0, 0x32, 2, b'{', b'}']);
    }

    #[test]
    fn a_long_payload_uses_a_multi_byte_length() {
        let m = CastMessage { text: Some("x".repeat(300)), ..Default::default() };
        let back = decode(&encode(&m)).unwrap();
        assert_eq!(back.text.unwrap().len(), 300);
    }

    #[test]
    fn binary_payloads_and_unknown_fields_are_kept_or_skipped() {
        let m = CastMessage { source: "s".into(), binary: Some(vec![1, 2, 3, 0xff]), ..Default::default() };
        assert_eq!(decode(&encode(&m)).unwrap().binary, Some(vec![1, 2, 3, 0xff]));
        let mut b = encode(&m);
        b.extend_from_slice(&[0x40, 5]); // field 8, varint: unknown
        b.extend_from_slice(&[0x4a, 2, 9, 9]); // field 9, bytes: unknown
        assert_eq!(decode(&b).unwrap().source, "s");
    }

    #[test]
    fn damaged_bytes_are_refused_not_trusted() {
        let b = encode(&CastMessage::json("a", "b", "c", &json!({})));
        for cut in 1..b.len() {
            // Every cut either is still a valid shorter message or is refused; never a panic.
            let _ = decode(&b[..cut]);
        }
        assert!(decode(&[0x12, 0x7f, b'a']).is_none(), "a length longer than what is there");
        assert!(decode(&[0x0b]).is_none(), "an unsupported wire type");
        assert!(decode(&[0x80; 12]).is_none(), "a number that never ends");
    }

    #[test]
    fn frames_are_read_in_pieces_and_one_at_a_time() {
        let a = CastMessage::json("1", "2", "n", &json!({"a": 1}));
        let b = CastMessage::json("3", "4", "n", &json!({"b": 2}));
        let mut wire = vec![];
        write_frame(&mut wire, &a).unwrap();
        write_frame(&mut wire, &b).unwrap();
        let mut buf = vec![];
        let mut got = vec![];
        for chunk in wire.chunks(3) {
            buf.extend_from_slice(chunk);
            while let Some(m) = take_frame(&mut buf).unwrap() {
                got.push(m);
            }
        }
        assert_eq!(got, vec![a.clone(), b]);
        assert_eq!(read_frame(&mut &wire[..]).unwrap(), a);
    }

    #[test]
    fn a_huge_length_is_refused_before_anything_is_allocated() {
        let mut buf = (MAX_MESSAGE as u32 + 1).to_be_bytes().to_vec();
        assert!(take_frame(&mut buf).is_err());
        assert!(read_frame(&mut &buf[..]).is_err());
    }
}
