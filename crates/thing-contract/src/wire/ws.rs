//! Shared Thing 2 binary WebSocket frame envelope.
//!
//! Pure Rust with zero WebSocket crate dependency, used by `thing-web` (inside WASM),
//! future `thing-native`, and Thing 2 WebSocket providers. Every frame is a `u8` tag
//! followed by big-endian `u32` length-prefixed UTF-8 strings and raw byte slices,
//! capped at [`MAX_FRAME_BYTES`] (16 MiB).

use std::fmt;
use std::io::Cursor;

use cultcache_rs::{SchemaCatalogMember, check_payload_depth};

/// Maximum permitted binary WebSocket frame size (16 MiB).
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

pub const TAG_SCHEMA_CATALOG: u8 = 0x01;
pub const TAG_ADMIT_CONTRACT: u8 = 0x02;
pub const TAG_ADMIT_STATE: u8 = 0x03;
pub const TAG_REMOVE_RECORD: u8 = 0x04;
pub const TAG_MOUNT_SURFACE: u8 = 0x05;
pub const TAG_COMMAND_INVOCATION: u8 = 0x10;

/// One binary WebSocket frame carried between a Thing 2 provider and a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// `0x01`: schema catalog member rows (`members` MessagePack-encoded).
    SchemaCatalog {
        schema_name: String,
        members: Vec<SchemaCatalogMember>,
    },
    /// `0x02`: a contract record (`SurfaceDocument`, `CompositionDocument`, `CommandResult`, `AssetCatalog`).
    AdmitContract {
        provider_id: String,
        schema_name: String,
        record_key: String,
        stored_at: String,
        payload: Vec<u8>,
    },
    /// `0x03`: a provider-owned state record decoded via a previously registered schema.
    AdmitState {
        provider_id: String,
        schema_name: String,
        record_key: String,
        payload: Vec<u8>,
    },
    /// `0x04`: remove a contract or state record by address.
    RemoveRecord {
        provider_id: String,
        schema_name: String,
        record_key: String,
    },
    /// `0x05`: instruct the host to mount/show the named surface key from `provider_id`.
    MountSurface {
        provider_id: String,
        surface_key: String,
    },
    /// `0x10`: outbound `CommandInvocation` bytes from host to `provider_id`.
    CommandInvocation {
        provider_id: String,
        payload: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameError {
    EmptyFrame,
    FrameTooLarge { len: usize },
    UnknownTag(u8),
    UnexpectedEof,
    InvalidUtf8,
    TrailingBytes(usize),
    MalformedCatalog(String),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyFrame => f.write_str("empty WS frame"),
            Self::FrameTooLarge { len } => write!(f, "WS frame size {len} exceeds {MAX_FRAME_BYTES}"),
            Self::UnknownTag(tag) => write!(f, "unknown WS frame tag 0x{tag:02x}"),
            Self::UnexpectedEof => f.write_str("unexpected EOF in WS frame"),
            Self::InvalidUtf8 => f.write_str("invalid UTF-8 in WS frame"),
            Self::TrailingBytes(n) => write!(f, "{n} trailing bytes in WS frame"),
            Self::MalformedCatalog(detail) => write!(f, "malformed schema catalog: {detail}"),
        }
    }
}

impl std::error::Error for FrameError {}

fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), FrameError> {
    let len = u32::try_from(bytes.len()).map_err(|_| FrameError::FrameTooLarge { len: bytes.len() })?;
    let next_len = out.len().saturating_add(4).saturating_add(bytes.len());
    if next_len > MAX_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge { len: next_len });
    }
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn push_str(out: &mut Vec<u8>, s: &str) -> Result<(), FrameError> {
    push_bytes(out, s.as_bytes())
}

fn read_bytes<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8], FrameError> {
    let rest = buf.get(*pos..).ok_or(FrameError::UnexpectedEof)?;
    if rest.len() < 4 {
        return Err(FrameError::UnexpectedEof);
    }
    let len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
    *pos += 4;
    let body = buf.get(*pos..).ok_or(FrameError::UnexpectedEof)?;
    if len > body.len() {
        return Err(FrameError::UnexpectedEof);
    }
    let slice = &body[..len];
    *pos += len;
    Ok(slice)
}

fn read_str(buf: &[u8], pos: &mut usize) -> Result<String, FrameError> {
    let bytes = read_bytes(buf, pos)?;
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| FrameError::InvalidUtf8)
}

/// Encode a [`Frame`] into its canonical binary WebSocket envelope.
pub fn encode(frame: &Frame) -> Result<Vec<u8>, FrameError> {
    let mut out = Vec::with_capacity(64);
    match frame {
        Frame::SchemaCatalog { schema_name, members } => {
            out.push(TAG_SCHEMA_CATALOG);
            push_str(&mut out, schema_name)?;
            let members_msgpack =
                rmp_serde::to_vec(members).map_err(|e| FrameError::MalformedCatalog(e.to_string()))?;
            push_bytes(&mut out, &members_msgpack)?;
        }
        Frame::AdmitContract { provider_id, schema_name, record_key, stored_at, payload } => {
            out.push(TAG_ADMIT_CONTRACT);
            push_str(&mut out, provider_id)?;
            push_str(&mut out, schema_name)?;
            push_str(&mut out, record_key)?;
            push_str(&mut out, stored_at)?;
            push_bytes(&mut out, payload)?;
        }
        Frame::AdmitState { provider_id, schema_name, record_key, payload } => {
            out.push(TAG_ADMIT_STATE);
            push_str(&mut out, provider_id)?;
            push_str(&mut out, schema_name)?;
            push_str(&mut out, record_key)?;
            push_bytes(&mut out, payload)?;
        }
        Frame::RemoveRecord { provider_id, schema_name, record_key } => {
            out.push(TAG_REMOVE_RECORD);
            push_str(&mut out, provider_id)?;
            push_str(&mut out, schema_name)?;
            push_str(&mut out, record_key)?;
        }
        Frame::MountSurface { provider_id, surface_key } => {
            out.push(TAG_MOUNT_SURFACE);
            push_str(&mut out, provider_id)?;
            push_str(&mut out, surface_key)?;
        }
        Frame::CommandInvocation { provider_id, payload } => {
            out.push(TAG_COMMAND_INVOCATION);
            push_str(&mut out, provider_id)?;
            push_bytes(&mut out, payload)?;
        }
    }
    Ok(out)
}

/// Decode a binary WebSocket frame envelope, rejecting empty, oversized, truncated,
/// malformed, unknown-tag, or trailing-byte inputs.
pub fn decode(bytes: &[u8]) -> Result<Frame, FrameError> {
    if bytes.is_empty() {
        return Err(FrameError::EmptyFrame);
    }
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge { len: bytes.len() });
    }
    let tag = bytes[0];
    let mut pos = 1usize;
    let frame = match tag {
        TAG_SCHEMA_CATALOG => {
            let schema_name = read_str(bytes, &mut pos)?;
            let members_bytes = read_bytes(bytes, &mut pos)?;
            check_payload_depth(members_bytes)
                .map_err(|e| FrameError::MalformedCatalog(format!("depth refused: {e}")))?;
            let mut cursor = Cursor::new(members_bytes);
            let members: Vec<SchemaCatalogMember> = rmp_serde::from_read(&mut cursor)
                .map_err(|e| FrameError::MalformedCatalog(e.to_string()))?;
            if cursor.position() as usize != members_bytes.len() {
                return Err(FrameError::MalformedCatalog(format!(
                    "{} trailing bytes in members payload",
                    members_bytes.len() - cursor.position() as usize
                )));
            }
            Frame::SchemaCatalog { schema_name, members }
        }
        TAG_ADMIT_CONTRACT => Frame::AdmitContract {
            provider_id: read_str(bytes, &mut pos)?,
            schema_name: read_str(bytes, &mut pos)?,
            record_key: read_str(bytes, &mut pos)?,
            stored_at: read_str(bytes, &mut pos)?,
            payload: read_bytes(bytes, &mut pos)?.to_vec(),
        },
        TAG_ADMIT_STATE => Frame::AdmitState {
            provider_id: read_str(bytes, &mut pos)?,
            schema_name: read_str(bytes, &mut pos)?,
            record_key: read_str(bytes, &mut pos)?,
            payload: read_bytes(bytes, &mut pos)?.to_vec(),
        },
        TAG_REMOVE_RECORD => Frame::RemoveRecord {
            provider_id: read_str(bytes, &mut pos)?,
            schema_name: read_str(bytes, &mut pos)?,
            record_key: read_str(bytes, &mut pos)?,
        },
        TAG_MOUNT_SURFACE => Frame::MountSurface {
            provider_id: read_str(bytes, &mut pos)?,
            surface_key: read_str(bytes, &mut pos)?,
        },
        TAG_COMMAND_INVOCATION => Frame::CommandInvocation {
            provider_id: read_str(bytes, &mut pos)?,
            payload: read_bytes(bytes, &mut pos)?.to_vec(),
        },
        other => return Err(FrameError::UnknownTag(other)),
    };
    if pos != bytes.len() {
        return Err(FrameError::TrailingBytes(bytes.len() - pos));
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProviderId, Segment, keys::surface_key, provider_of_surface_key};

    fn sample_member() -> SchemaCatalogMember {
        SchemaCatalogMember {
            slot: 0,
            member_name: "hits".into(),
            type_name: "System.Int64".into(),
            is_reference: false,
            is_many: false,
            target_schema_name: None,
            is_name: false,
            index_alias: None,
        }
    }

    #[test]
    fn round_trip_all_six_frame_tags() {
        let frames = [
            Frame::SchemaCatalog {
                schema_name: "ygg.traffic.v1".into(),
                members: vec![sample_member()],
            },
            Frame::AdmitContract {
                provider_id: "ygg.dash".into(),
                schema_name: "gamecult.thing.surface.v1".into(),
                record_key: "thing:surface:ygg.dash.main".into(),
                stored_at: "2026-12-28T00:00:00Z".into(),
                payload: vec![0x91, 0x01],
            },
            Frame::AdmitState {
                provider_id: "ygg.dash".into(),
                schema_name: "ygg.traffic.v1".into(),
                record_key: "state:main".into(),
                payload: vec![0x91, 0x2a],
            },
            Frame::RemoveRecord {
                provider_id: "ygg.dash".into(),
                schema_name: "ygg.traffic.v1".into(),
                record_key: "state:main".into(),
            },
            Frame::MountSurface {
                provider_id: "ygg.dash".into(),
                surface_key: "thing:surface:ygg.dash.main".into(),
            },
            Frame::CommandInvocation {
                provider_id: "ygg.dash".into(),
                payload: vec![0x92, 0xa2, b'o', b'k', 0x01],
            },
        ];

        for frame in &frames {
            let encoded = encode(frame).expect("encode succeeds");
            let decoded = decode(&encoded).expect("decode succeeds");
            assert_eq!(&decoded, frame);
        }
    }

    #[test]
    fn rejects_empty_oversized_unknown_trailing_truncated_and_bad_utf8() {
        assert_eq!(decode(&[]), Err(FrameError::EmptyFrame));

        let oversized = vec![TAG_MOUNT_SURFACE; MAX_FRAME_BYTES + 1];
        assert_eq!(decode(&oversized), Err(FrameError::FrameTooLarge { len: MAX_FRAME_BYTES + 1 }));

        assert_eq!(decode(&[0x7f]), Err(FrameError::UnknownTag(0x7f)));

        let mount = Frame::MountSurface {
            provider_id: "p".into(),
            surface_key: "thing:surface:p.s".into(),
        };
        let mut bytes = encode(&mount).unwrap();
        bytes.push(0x00);
        assert_eq!(decode(&bytes), Err(FrameError::TrailingBytes(1)));

        let truncated = &bytes[..bytes.len() - 2];
        assert_eq!(decode(truncated), Err(FrameError::UnexpectedEof));
        // Truncated length prefix (< 4 bytes after tag).
        assert_eq!(decode(&[TAG_MOUNT_SURFACE]), Err(FrameError::UnexpectedEof));
        assert_eq!(decode(&[TAG_MOUNT_SURFACE, 0, 0]), Err(FrameError::UnexpectedEof));
        assert_eq!(decode(&[TAG_MOUNT_SURFACE, 0, 0, 1]), Err(FrameError::UnexpectedEof));

        // Two trailing bytes verify `bytes.len() - pos` subtraction rather than division.
        let mut two_trailing = encode(&mount).unwrap();
        two_trailing.extend_from_slice(&[0xaa, 0xbb]);
        assert_eq!(decode(&two_trailing), Err(FrameError::TrailingBytes(2)));

        let bad_utf8 = vec![TAG_MOUNT_SURFACE, 0, 0, 0, 1, 0xff, 0, 0, 0, 1, b'a'];
        assert_eq!(decode(&bad_utf8), Err(FrameError::InvalidUtf8));
    }

    #[test]
    fn frame_size_limit_and_error_display_are_exact() {
        assert_eq!(MAX_FRAME_BYTES, 16 * 1024 * 1024);

        // Exact MAX_FRAME_BYTES frame: 1 (tag) + 4 (provider len) + 0 + 4 (payload len) + payload.
        let max_payload = vec![0x55u8; MAX_FRAME_BYTES - 9];
        let max_frame = Frame::CommandInvocation {
            provider_id: String::new(),
            payload: max_payload,
        };
        let encoded = encode(&max_frame).expect("exact MAX_FRAME_BYTES must encode");
        assert_eq!(encoded.len(), MAX_FRAME_BYTES);
        assert_eq!(decode(&encoded), Ok(max_frame));

        let too_big = Frame::CommandInvocation {
            provider_id: String::new(),
            payload: vec![0x55u8; MAX_FRAME_BYTES - 8],
        };
        assert_eq!(
            encode(&too_big),
            Err(FrameError::FrameTooLarge { len: MAX_FRAME_BYTES + 1 })
        );

        let errors = [
            FrameError::EmptyFrame,
            FrameError::FrameTooLarge { len: MAX_FRAME_BYTES + 1 },
            FrameError::UnknownTag(0x99),
            FrameError::UnexpectedEof,
            FrameError::InvalidUtf8,
            FrameError::TrailingBytes(2),
            FrameError::MalformedCatalog("bad".into()),
        ];
        for err in errors {
            let msg = err.to_string();
            assert!(!msg.is_empty(), "FrameError::Display must not be empty");
        }
    }

    #[test]
    fn rejects_malformed_or_deep_schema_catalog_members() {
        let mut frame = Vec::new();
        frame.push(TAG_SCHEMA_CATALOG);
        push_str(&mut frame, "bad.schema.v1").unwrap();
        // Valid msgpack array with trailing byte inside members payload
        let mut members_bytes = rmp_serde::to_vec(&vec![sample_member()]).unwrap();
        members_bytes.push(0x01);
        push_bytes(&mut frame, &members_bytes).unwrap();
        assert!(matches!(decode(&frame), Err(FrameError::MalformedCatalog(_))));

        // Deeply nested msgpack container exceeding depth 256
        let mut deep_frame = Vec::new();
        deep_frame.push(TAG_SCHEMA_CATALOG);
        push_str(&mut deep_frame, "deep.schema.v1").unwrap();
        let deep = vec![0x91u8; 300];
        push_bytes(&mut deep_frame, &deep).unwrap();
        assert!(matches!(decode(&deep_frame), Err(FrameError::MalformedCatalog(_))));
    }

    #[test]
    fn golden_all_six_tags_bytes_are_pinned() {
        let schema_cat = encode(&Frame::SchemaCatalog {
            schema_name: "s".into(),
            members: vec![sample_member()],
        })
        .unwrap();
        let expected_cat = vec![
            0x01,
            0, 0, 0, 1, b's',
            0, 0, 0, 26,
            0x91, 0x98, 0x00,
            0xa4, b'h', b'i', b't', b's',
            0xac, b'S', b'y', b's', b't', b'e', b'm', b'.', b'I', b'n', b't', b'6', b'4',
            0xc2, 0xc2, 0xc0, 0xc2, 0xc0,
        ];
        assert_eq!(schema_cat, expected_cat);
        assert_eq!(
            decode(&expected_cat).unwrap(),
            Frame::SchemaCatalog { schema_name: "s".into(), members: vec![sample_member()] }
        );

        let admit_contract = encode(&Frame::AdmitContract {
            provider_id: "p".into(),
            schema_name: "sc".into(),
            record_key: "k".into(),
            stored_at: "t".into(),
            payload: vec![0x91, 0x01],
        })
        .unwrap();
        assert_eq!(
            admit_contract,
            vec![
                0x02,
                0, 0, 0, 1, b'p',
                0, 0, 0, 2, b's', b'c',
                0, 0, 0, 1, b'k',
                0, 0, 0, 1, b't',
                0, 0, 0, 2, 0x91, 0x01,
            ]
        );

        let admit_state = encode(&Frame::AdmitState {
            provider_id: "p".into(),
            schema_name: "sc".into(),
            record_key: "k".into(),
            payload: vec![0x91, 0x2a],
        })
        .unwrap();
        assert_eq!(
            admit_state,
            vec![
                0x03,
                0, 0, 0, 1, b'p',
                0, 0, 0, 2, b's', b'c',
                0, 0, 0, 1, b'k',
                0, 0, 0, 2, 0x91, 0x2a,
            ]
        );

        let remove = encode(&Frame::RemoveRecord {
            provider_id: "p".into(),
            schema_name: "sc".into(),
            record_key: "k".into(),
        })
        .unwrap();
        assert_eq!(
            remove,
            vec![
                0x04,
                0, 0, 0, 1, b'p',
                0, 0, 0, 2, b's', b'c',
                0, 0, 0, 1, b'k',
            ]
        );

        let mount = encode(&Frame::MountSurface {
            provider_id: "ygg.dash".into(),
            surface_key: "thing:surface:ygg.dash.main".into(),
        })
        .unwrap();
        assert_eq!(
            mount,
            vec![
                0x05,
                0, 0, 0, 8, b'y', b'g', b'g', b'.', b'd', b'a', b's', b'h',
                0, 0, 0, 27,
                b't', b'h', b'i', b'n', b'g', b':', b's', b'u', b'r', b'f', b'a', b'c', b'e', b':',
                b'y', b'g', b'g', b'.', b'd', b'a', b's', b'h', b'.', b'm', b'a', b'i', b'n',
            ]
        );

        let inv = encode(&Frame::CommandInvocation {
            provider_id: "p1".into(),
            payload: vec![0x91, 0x07],
        })
        .unwrap();
        assert_eq!(inv, vec![0x10, 0, 0, 0, 2, b'p', b'1', 0, 0, 0, 2, 0x91, 0x07]);
    }

    #[test]
    fn decodes_frames_with_empty_final_field_len4() {
        let frames = [
            Frame::CommandInvocation {
                provider_id: "p".into(),
                payload: Vec::new(),
            },
            Frame::MountSurface {
                provider_id: "p".into(),
                surface_key: String::new(),
            },
            Frame::RemoveRecord {
                provider_id: "p".into(),
                schema_name: "s".into(),
                record_key: String::new(),
            },
            Frame::AdmitState {
                provider_id: "p".into(),
                schema_name: "s".into(),
                record_key: "k".into(),
                payload: Vec::new(),
            },
            Frame::AdmitContract {
                provider_id: "p".into(),
                schema_name: "s".into(),
                record_key: "k".into(),
                stored_at: String::new(),
                payload: Vec::new(),
            },
        ];
        for frame in &frames {
            let encoded = encode(frame).unwrap();
            assert_eq!(&encoded[encoded.len() - 4..], &[0, 0, 0, 0]);
            assert_eq!(decode(&encoded).unwrap(), *frame);
        }
    }

    #[test]
    fn provider_of_surface_key_inverts_surface_key() {
        let provider = ProviderId::new("org.gamecult.ygg");
        let label = Segment::new("dashboard").unwrap();
        let key = surface_key(&provider, &label);
        assert_eq!(provider_of_surface_key(&key), Some("org.gamecult.ygg"));
        assert_eq!(provider_of_surface_key("thing:composition:a.b.v1"), None);
        assert_eq!(provider_of_surface_key("thing:surface:.label"), None);
        assert_eq!(provider_of_surface_key("thing:surface:prov."), None);
        assert_eq!(provider_of_surface_key("thing:surface:nodot"), None);
    }
}
