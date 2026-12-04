// SPDX-License-Identifier: GPL-2.0-only
use std::io;

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};

use crate::sys::invalid;

const KEYS: [[u8; 16]; 2] = [
    *b"thermalopenssl.h",
    [0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93, 0x17, 0x2a],
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    Plain,
    Key0,
    Key1,
}

impl Encoding {
    pub fn key_number(self) -> Option<u8> {
        match self {
            Self::Plain => None,
            Self::Key0 => Some(0),
            Self::Key1 => Some(1),
        }
    }

    pub fn encode(self, bytes: &[u8]) -> Vec<u8> {
        let Some(index) = self.key_number() else { return bytes.to_vec() };
        let key = &KEYS[index as usize];
        cbc::Encryptor::<aes::Aes128>::new_from_slices(key, key)
            .expect("AES-128 key and IV are 16 bytes")
            .encrypt_padded_vec_mut::<Pkcs7>(bytes)
    }
}

pub struct Decoded {
    pub bytes: Vec<u8>,
    pub encoding: Encoding,
}

impl Decoded {
    pub fn text(&self) -> io::Result<&str> {
        std::str::from_utf8(&self.bytes).map_err(|_| invalid("温控配置文本不是有效 UTF-8"))
    }
}

fn looks_plain(bytes: &[u8]) -> bool {
    bytes.starts_with(b"[") && bytes.iter().filter(|&&b| {
        (b' '..=b'~').contains(&b) || matches!(b, b'\r' | b'\n' | b'\t')
    }).count() >= bytes.len() - bytes.len() / 50
}

pub fn decode(bytes: &[u8]) -> io::Result<Decoded> {
    if looks_plain(bytes) {
        return Ok(Decoded { bytes: bytes.to_vec(), encoding: Encoding::Plain });
    }
    if !bytes.is_empty() && bytes.len() % 16 == 0 {
        for encoding in [Encoding::Key0, Encoding::Key1] {
            let key = &KEYS[encoding.key_number().expect("encrypted encoding") as usize];
            let plain = cbc::Decryptor::<aes::Aes128>::new_from_slices(key, key)
                .expect("AES-128 key and IV are 16 bytes")
                .decrypt_padded_vec_mut::<Pkcs7>(bytes);
            if let Ok(bytes) = plain {
                if looks_plain(&bytes) {
                    return Ok(Decoded { bytes, encoding });
                }
            }
        }
    }
    Err(invalid("无法识别温控配置的明文或加密格式"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_both_keys_and_passes_plain_bytes_through() {
        let plain = b"[TEST]\r\nsensor\tTEST_SENSOR  \r\ntrig 10000\r\n";
        for encoding in [Encoding::Key0, Encoding::Key1, Encoding::Plain] {
            let bytes = encoding.encode(plain);
            if encoding != Encoding::Plain {
                assert_ne!(bytes.as_slice(), plain);
            }
            let decoded = decode(&bytes).unwrap();
            assert_eq!(decoded.encoding, encoding);
            assert_eq!(decoded.bytes.as_slice(), plain);
        }
        assert!(decode(b"[not\x00a\x00thermal\x00file]").is_err());
    }
}
