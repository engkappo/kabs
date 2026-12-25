# The `.kabs` format, version 1

All integers are little-endian. Offsets count from the start of the archive.

```
header | block 0..n (any order) | index | trailer | [recovery record]
```

## Header

| Bytes | Field |
| --- | --- |
| 6 | `KABS 1A 01` |
| 1 | flags: bit 0 = encrypted |
| 1 | reserved, 0 |
| 16 | random archive id |
| 16 + 4 + 4 + 4 | if encrypted: Argon2id salt, memory (KiB), iterations, lanes |

## Blocks

A block is up to 4–64 MiB of concatenated file chunks, compressed with one codec
(0 store, 1 zstd, 2 xz/LZMA2, 3 brotli). If encrypted it is stored as
`nonce(24) || XChaCha20-Poly1305 ciphertext`, with the archive id and block
number as associated data.

## Index

A [postcard](https://docs.rs/postcard)-encoded structure, compressed with zstd
and, if encrypted, sealed with the header as associated data. It holds:

* entries: path (`/` separated), folder flag, size, modification time, mode, chunk ids
* chunks: block number, offset in the block, length
* blocks: offset, stored length, raw length, codec, BLAKE3 of the raw data
* creation time and comment

Two files that share data list the same chunk id.

## Trailer (64 bytes)

index offset (8), stored length (8), raw length (8), BLAKE3 of the stored index
(32), `KABSEND1` (8).

## Recovery record

```
head | parity shards | head (copy) | protected length (8) | head length (8) | KABSRRF1
```

The protected region (header through trailer) is cut into equal shards. Shard
`i` belongs to group `i mod groups`, at most 128 data shards per group, and each
group gets its own Reed-Solomon parity. `head` is `KABSRR1\0`, a length, the
postcard-encoded parameters with a 128-bit hash of every data and parity shard,
and a BLAKE3 of those parameters.

## Volumes and self-extraction

Split volumes `name.kabs.001`, `.002`, … are the byte stream above, cut at any
point. A self-extracting program is `program | archive | archive length (8) |
KABSSFX1`.
