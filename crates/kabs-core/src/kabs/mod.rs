//! The `.kabs` container. See `docs/FORMAT.md`.

pub(crate) mod create;
pub(crate) mod extract;
pub(crate) mod update;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::crypto::{Cipher, KdfParams};
use crate::io_util::Volumes;
use crate::{Error, Result};

pub(crate) const MAGIC: &[u8; 6] = b"KABS\x1a\x01";
pub(crate) const END_MAGIC: &[u8; 8] = b"KABSEND1";
pub(crate) const TRAILER_LEN: u64 = 64;
const FLAG_ENCRYPTED: u8 = 1;

/// Largest block and index sizes a reader will accept.
const MAX_BLOCK: u32 = 1 << 28;
const MAX_INDEX: u64 = 1 << 29;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Index {
    pub entries: Vec<Entry>,
    pub chunks: Vec<Chunk>,
    pub blocks: Vec<Block>,
    pub created: i64,
    pub comment: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
    pub mode: u32,
    /// Indices into `Index::chunks`, in file order.
    pub chunks: Vec<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Chunk {
    pub block: u32,
    pub offset: u32,
    pub len: u32,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct Block {
    pub offset: u64,
    pub stored_len: u64,
    pub raw_len: u32,
    pub codec: u8,
    /// BLAKE3 of the uncompressed block.
    pub hash: [u8; 32],
}

pub(crate) struct Header {
    pub id: [u8; 16],
    pub kdf: Option<KdfParams>,
}

impl Header {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(if self.kdf.is_some() {
            FLAG_ENCRYPTED
        } else {
            0
        });
        out.push(0);
        out.extend_from_slice(&self.id);
        if let Some(k) = &self.kdf {
            out.extend_from_slice(&k.salt);
            out.extend_from_slice(&k.memory_kib.to_le_bytes());
            out.extend_from_slice(&k.iterations.to_le_bytes());
            out.extend_from_slice(&k.lanes.to_le_bytes());
        }
        out
    }

    fn read(src: &mut Volumes) -> Result<Self> {
        let fixed = src.read_at(0, 24)?;
        if &fixed[..6] != MAGIC {
            return Err(Error::corrupt("this is not a Kabs archive"));
        }
        let id = fixed[8..24].try_into().map_err(Error::other)?;
        let kdf = if fixed[6] & FLAG_ENCRYPTED != 0 {
            let k = src.read_at(24, 28)?;
            let word = |at: usize| u32::from_le_bytes([k[at], k[at + 1], k[at + 2], k[at + 3]]);
            Some(KdfParams {
                salt: k[..16].try_into().map_err(Error::other)?,
                memory_kib: word(16),
                iterations: word(20),
                lanes: word(24),
            })
        } else {
            None
        };
        Ok(Self { id, kdf })
    }
}

pub(crate) fn block_aad(id: &[u8; 16], number: u32) -> Vec<u8> {
    [id.as_slice(), b"block", &number.to_le_bytes()].concat()
}

/// The index is bound to the header, so neither can be swapped or edited.
pub(crate) fn index_aad(header: &Header) -> Vec<u8> {
    [header.to_bytes().as_slice(), b"index"].concat()
}

pub(crate) struct Archive {
    pub header: Header,
    pub index: Index,
    pub cipher: Option<Cipher>,
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(b)
}

/// Offset of the trailer: at the end, or just before a recovery record.
fn find_trailer(src: &mut Volumes) -> Result<Vec<u8>> {
    let len = src.len();
    let missing = || Error::corrupt("the end of the archive is missing; try `repair`");
    if len < TRAILER_LEN {
        return Err(missing());
    }
    let tail = src.read_at(len - TRAILER_LEN, TRAILER_LEN as usize)?;
    if &tail[56..] == END_MAGIC {
        return Ok(tail);
    }
    if let Some(body) = crate::recovery::protected_length(src)? {
        if body >= TRAILER_LEN {
            let t = src.read_at(body - TRAILER_LEN, TRAILER_LEN as usize)?;
            if &t[56..] == END_MAGIC {
                return Ok(t);
            }
        }
    }
    Err(missing())
}

impl Archive {
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self> {
        let mut src = Volumes::open(path)?;
        let header = Header::read(&mut src)?;
        let cipher = match &header.kdf {
            None => None,
            Some(kdf) => {
                let password = password.filter(|p| !p.is_empty());
                Some(Cipher::derive(
                    password.ok_or(Error::PasswordRequired)?,
                    kdf,
                )?)
            }
        };

        let trailer = find_trailer(&mut src)?;
        let offset = u64_at(&trailer, 0);
        let stored_len = u64_at(&trailer, 8);
        let raw_len = u64_at(&trailer, 16);
        if stored_len > MAX_INDEX || raw_len > MAX_INDEX {
            return Err(Error::corrupt("the file list is implausibly large"));
        }
        let stored = src.read_at(offset, stored_len as usize)?;
        if blake3::hash(&stored).as_bytes() != &trailer[24..56] {
            return Err(Error::corrupt(
                "the file list does not match its checksum; try `repair`",
            ));
        }
        let packed = match &cipher {
            Some(c) => c.open(&stored, &index_aad(&header))?,
            None => stored,
        };
        let raw = crate::codec::decode_block(crate::Codec::Zstd, &packed, raw_len as usize)?;
        let index: Index = postcard::from_bytes(&raw)
            .map_err(|e| Error::corrupt(format!("unreadable file list: {e}")))?;
        validate(&index)?;
        Ok(Self {
            header,
            index,
            cipher,
        })
    }

    /// Read and decrypt one block, leaving it compressed.
    pub fn read_packed(&self, src: &mut Volumes, number: u32) -> Result<Vec<u8>> {
        let block = self.index.blocks[number as usize];
        if block.stored_len > u64::from(MAX_BLOCK) * 2 {
            return Err(Error::corrupt("a block is implausibly large"));
        }
        let stored = src.read_at(block.offset, block.stored_len as usize)?;
        Ok(match &self.cipher {
            Some(c) => c
                .open(&stored, &block_aad(&self.header.id, number))
                .map_err(|_| {
                    Error::corrupt(format!(
                        "block {number} failed authentication; try `repair`"
                    ))
                })?,
            None => stored,
        })
    }

    /// Read, decrypt, decompress and check one block.
    pub fn read_block(&self, src: &mut Volumes, number: u32) -> Result<Vec<u8>> {
        let packed = self.read_packed(src, number)?;
        let block = self.index.blocks[number as usize];
        let codec = crate::Codec::from_id(block.codec)?;
        let raw = crate::codec::decode_block(codec, &packed, block.raw_len as usize)
            .map_err(|e| Error::corrupt(format!("block {number}: {e}")))?;
        if blake3::hash(&raw).as_bytes() != &block.hash {
            return Err(Error::corrupt(format!(
                "block {number} checksum mismatch; try `repair`"
            )));
        }
        Ok(raw)
    }
}

/// Reject any reference that points outside its target.
fn validate(index: &Index) -> Result<()> {
    if index.blocks.iter().any(|b| b.raw_len > MAX_BLOCK) {
        return Err(Error::corrupt("a block is implausibly large"));
    }
    for c in &index.chunks {
        let block = index
            .blocks
            .get(c.block as usize)
            .ok_or_else(|| Error::corrupt("a chunk points to a missing block"))?;
        if u64::from(c.offset) + u64::from(c.len) > u64::from(block.raw_len) {
            return Err(Error::corrupt("a chunk runs past its block"));
        }
    }
    for e in &index.entries {
        let mut total = 0u64;
        for &id in &e.chunks {
            let chunk = index
                .chunks
                .get(id as usize)
                .ok_or_else(|| Error::corrupt("a file points to a missing chunk"))?;
            total += u64::from(chunk.len);
        }
        if total != e.size {
            return Err(Error::corrupt(format!(
                "{}: size does not match its data",
                e.path
            )));
        }
    }
    Ok(())
}
