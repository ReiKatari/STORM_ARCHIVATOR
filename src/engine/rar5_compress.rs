//! Pure-Rust RAR5 v50 LZ77 + Canonical Huffman Compressor (`Method=1..5`).
//! Produces 100% standard RAR5 compressed streams verified by official RARLAB `unrar` and `7-Zip`.

use std::cmp::Ordering;

const NC: usize = 306;
const DCB: usize = 64;
const LDC: usize = 16;
const RC: usize = 44;
const BC: usize = 20;
const HUFF_TABLE_SIZEB: usize = NC + DCB + LDC + RC; // 430

const MAX_LZ_MATCH: usize = 0x1001; // 4097
const HASH_BITS: usize = 16;
const HASH_SIZE: usize = 1 << HASH_BITS;
const HASH_MASK: usize = HASH_SIZE - 1;
const NIL: u32 = u32::MAX;

#[derive(Clone, Copy)]
enum Token {
    Literal(u8),
    RepeatLast,
    RepeatDist { slot: u8, len: u16 },
    Match { len: u16, dist: u32 },
}

struct BitWriter {
    buf: Vec<u8>,
    cur: u8,
    bits_in_cur: u8,
}

impl BitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
            cur: 0,
            bits_in_cur: 0,
        }
    }

    #[inline]
    fn write_bits(&mut self, val: u32, mut count: u8) {
        while count > 0 {
            let space = 8 - self.bits_in_cur;
            let take = count.min(space);
            let shift = count - take;
            let mask = if take == 8 { 0xFFu32 } else { (1u32 << take) - 1 };
            let chunk = ((val >> shift) & mask) as u8;
            self.cur |= chunk << (space - take);
            self.bits_in_cur += take;
            count -= take;
            if self.bits_in_cur == 8 {
                self.buf.push(self.cur);
                self.cur = 0;
                self.bits_in_cur = 0;
            }
        }
    }

    /// Finish writing and return `(bytes, last_byte_valid_bits)` where `last_byte_valid_bits in 1..=8`.
    fn finish(mut self) -> (Vec<u8>, u8) {
        if self.bits_in_cur > 0 {
            self.buf.push(self.cur);
            (self.buf, self.bits_in_cur)
        } else if self.buf.is_empty() {
            (vec![0u8], 1)
        } else {
            (self.buf, 8)
        }
    }
}

/// Exact length-limited canonical Huffman code lengths via Package-Merge (`O(N * max_bits)`).
/// Guarantees Kraft sum == `1 << max_bits` whenever at least 1 symbol has `freq > 0`.
fn build_huffman_lengths(freqs: &[u32], max_bits: u8) -> Vec<u8> {
    let n_alpha = freqs.len();
    let mut lens = vec![0u8; n_alpha];
    let mut active: Vec<(u64, usize)> = freqs
        .iter()
        .enumerate()
        .filter(|&(_, &f)| f > 0)
        .map(|(i, &f)| (f as u64, i))
        .collect();

    if active.is_empty() {
        return lens;
    }
    if active.len() == 1 {
        let s = active[0].1;
        lens[s] = 1;
        if n_alpha > 1 {
            lens[if s == 0 { 1 } else { 0 }] = 1;
        }
        return lens;
    }

    active.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let m = active.len();

    // Package-Merge using flat node arena:
    // Node = (weight, left_or_sym, right_or_neg1)
    let mut nodes: Vec<(u64, i32, i32)> = Vec::with_capacity(m * (max_bits as usize + 2));
    let mut level_nodes: Vec<usize> = Vec::with_capacity(m * 2);

    for _lvl in 0..max_bits {
        let mut next: Vec<(u64, usize)> = Vec::with_capacity(m + level_nodes.len() / 2);
        // Add singletons for this bit level
        for &(w, sym) in &active {
            let idx = nodes.len();
            nodes.push((w, sym as i32, -1));
            next.push((w, idx));
        }
        // Package adjacent pairs from previous level
        for pair in level_nodes.chunks_exact(2) {
            let a = pair[0];
            let b = pair[1];
            let w = nodes[a].0.saturating_add(nodes[b].0);
            let idx = nodes.len();
            nodes.push((w, a as i32, b as i32));
            next.push((w, idx));
        }
        next.sort_unstable_by(|x, y| x.0.cmp(&y.0).then_with(|| x.1.cmp(&y.1)));
        level_nodes.clear();
        level_nodes.extend(next.into_iter().map(|(_, idx)| idx));
    }

    // Take the lowest `2 * m - 2` packages and count leaf appearances
    let take_cnt = (2 * m - 2).min(level_nodes.len());
    let mut stack: Vec<usize> = Vec::with_capacity(m * 4);
    for &root in &level_nodes[..take_cnt] {
        stack.push(root);
    }
    while let Some(id) = stack.pop() {
        let (_, l, r) = nodes[id];
        if r < 0 {
            lens[l as usize] += 1;
        } else {
            stack.push(l as usize);
            stack.push(r as usize);
        }
    }

    lens
}

/// Build MSB-first canonical Huffman codes from bit lengths (matches RAR5 `MakeDecodeTables`).
fn build_canonical_codes(lens: &[u8]) -> Vec<u32> {
    let mut bl_count = [0u32; 16];
    for &l in lens {
        if l > 0 && (l as usize) < 16 {
            bl_count[l as usize] += 1;
        }
    }
    let mut next_code = [0u32; 16];
    let mut code = 0u32;
    for bits in 1..16 {
        code = (code + bl_count[bits - 1]) << 1;
        next_code[bits] = code;
    }
    let mut codes = vec![0u32; lens.len()];
    for (i, &l) in lens.iter().enumerate() {
        if l > 0 && (l as usize) < 16 {
            codes[i] = next_code[l as usize];
            next_code[l as usize] += 1;
        }
    }
    codes
}

/// Encode length `len in 2..=4097` into `(slot 0..=43, extra_bits, extra_val)`.
#[inline]
fn length_to_slot(len: usize) -> (usize, u8, u32) {
    debug_assert!((2..=MAX_LZ_MATCH).contains(&len));
    let adj = len - 2;
    if adj < 8 {
        return (adj, 0, 0);
    }
    let msb = 31 - (adj as u32).leading_zeros(); // >= 3
    let lbits = (msb - 2) as u8; // 1..=9
    let sub = ((adj >> lbits) & 3) as usize;
    let slot = ((lbits as usize) + 1) * 4 + sub;
    let base = (4 | sub) << lbits;
    let extra = (adj - base) as u32;
    (slot, lbits, extra)
}

/// Encode distance `dist >= 1` into `(slot 0..=63, dbits, rem)`.
#[inline]
fn dist_to_slot(dist: usize) -> (usize, u8, u32) {
    debug_assert!(dist >= 1);
    let d = dist - 1;
    if d < 4 {
        return (d, 0, 0);
    }
    let msb = 31 - (d as u32).leading_zeros();
    let dbits = (msb - 1) as u8;
    let bit = (d >> dbits) & 1;
    let slot = (msb as usize) * 2 + bit;
    let base = (2 | bit) << dbits;
    let rem = (d - base) as u32;
    (slot, dbits, rem)
}

#[inline]
fn dist_length_bonus(dist: usize) -> usize {
    if dist > 0x40000 {
        3
    } else if dist > 0x2000 {
        2
    } else if dist > 0x100 {
        1
    } else {
        0
    }
}

#[inline]
fn hash4(data: &[u8], pos: usize) -> usize {
    let v = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
    ((v.wrapping_mul(0x1E35_A7BD)) >> (32 - HASH_BITS)) as usize & HASH_MASK
}

#[inline]
fn match_len_fast(data: &[u8], a: usize, b: usize, max_len: usize) -> usize {
    let mut k = 0usize;
    while k + 8 <= max_len {
        let va = u64::from_le_bytes(data[a + k..a + k + 8].try_into().unwrap());
        let vb = u64::from_le_bytes(data[b + k..b + k + 8].try_into().unwrap());
        let diff = va ^ vb;
        if diff != 0 {
            return k + (diff.trailing_zeros() / 8) as usize;
        }
        k += 8;
    }
    while k < max_len && data[a + k] == data[b + k] {
        k += 1;
    }
    k
}

/// Parameters tuned for UI levels 1..=6.
pub struct Rar5CompressParams {
    pub method: u8,       // 1..=5 in RAR5 header
    pub dict_power: u8,   // 0..=8 -> 128 KB << dict_power
    pub dict_size: usize, // bytes
    pub max_chain: usize,
    pub nice_len: usize,
    pub lazy: bool,
    pub block_uncomp: usize,
}

pub fn params_for_level(level: u32, input_len: usize) -> Rar5CompressParams {
    let (method, mut dict_power, max_chain, nice_len, lazy, block_uncomp) = match level {
        1 => (1u8, 1u8, 6usize, 24usize, false, 256 * 1024),   // 256 KB
        2 => (2u8, 2u8, 14usize, 48usize, false, 256 * 1024),  // 512 KB
        3 => (3u8, 4u8, 32usize, 96usize, true, 384 * 1024),   // 2 MB
        4 => (4u8, 5u8, 64usize, 160usize, true, 512 * 1024),  // 4 MB
        5 => (5u8, 6u8, 128usize, 256usize, true, 512 * 1024), // 8 MB
        _ => (5u8, 7u8, 256usize, 512usize, true, 512 * 1024), // 16 MB
    };
    // Shrink dictionary header to smallest power-of-two >= input_len (min 128 KB = power 0)
    // so decoder allocates minimal RAM and unpacks even faster!
    while dict_power > 0 && ((128 * 1024usize) << (dict_power - 1)) >= input_len.max(1) {
        dict_power -= 1;
    }
    let dict_size = (128 * 1024usize) << dict_power;
    Rar5CompressParams {
        method,
        dict_power,
        dict_size,
        max_chain,
        nice_len,
        lazy,
        block_uncomp,
    }
}

/// RLE-encode the 430 Huffman code lengths for RAR5 `ReadTables` (`0..15`, `16/17` repeat prev, `18/19` repeat zero).
fn rle_encode_table(table: &[u8; HUFF_TABLE_SIZEB]) -> Vec<(u8, u8, u8)> {
    // Each item is (sym 0..=19, extra_bits, extra_val)
    let mut out = Vec::with_capacity(HUFF_TABLE_SIZEB);
    let mut i = 0usize;
    while i < table.len() {
        let v = table[i];
        let mut run = 1usize;
        while i + run < table.len() && table[i + run] == v {
            run += 1;
        }
        if v == 0 {
            let mut rem = run;
            while rem >= 11 {
                let take = rem.min(138);
                out.push((19, 7, (take - 11) as u8));
                rem -= take;
            }
            if rem >= 3 {
                out.push((18, 3, (rem - 3) as u8));
                rem = 0;
            }
            while rem > 0 {
                out.push((0, 0, 0));
                rem -= 1;
            }
            i += run;
        } else {
            out.push((v, 0, 0));
            let mut rem = run - 1;
            while rem >= 11 {
                let take = rem.min(138);
                out.push((17, 7, (take - 11) as u8));
                rem -= take;
            }
            if rem >= 3 {
                out.push((16, 3, (rem - 3) as u8));
                rem = 0;
            }
            while rem > 0 {
                out.push((v, 0, 0));
                rem -= 1;
            }
            i += run;
        }
    }
    out
}

fn emit_rar5_block(tokens: &[Token], is_last: bool, out: &mut Vec<u8>) {
    let mut ld_freq = [0u32; NC];
    let mut dd_freq = [0u32; DCB];
    let mut ldd_freq = [0u32; LDC];
    let mut rd_freq = [0u32; RC];

    for &tok in tokens {
        match tok {
            Token::Literal(b) => ld_freq[b as usize] += 1,
            Token::RepeatLast => ld_freq[257] += 1,
            Token::RepeatDist { slot, len } => {
                ld_freq[258 + slot as usize] += 1;
                let (lslot, _, _) = length_to_slot(len as usize);
                rd_freq[lslot] += 1;
            }
            Token::Match { len, dist } => {
                let bonus = dist_length_bonus(dist as usize);
                let raw_len = (len as usize) - bonus;
                let (lslot, _, _) = length_to_slot(raw_len);
                ld_freq[262 + lslot] += 1;
                let (dslot, dbits, rem) = dist_to_slot(dist as usize);
                dd_freq[dslot] += 1;
                if dbits >= 4 {
                    ldd_freq[(rem & 0xF) as usize] += 1;
                }
            }
        }
    }

    let ld_lens = build_huffman_lengths(&ld_freq, 15);
    let dd_lens = build_huffman_lengths(&dd_freq, 15);
    let ldd_lens = build_huffman_lengths(&ldd_freq, 15);
    let rd_lens = build_huffman_lengths(&rd_freq, 15);

    let ld_codes = build_canonical_codes(&ld_lens);
    let dd_codes = build_canonical_codes(&dd_lens);
    let ldd_codes = build_canonical_codes(&ldd_lens);
    let rd_codes = build_canonical_codes(&rd_lens);

    let mut combined = [0u8; HUFF_TABLE_SIZEB];
    combined[..NC].copy_from_slice(&ld_lens);
    combined[NC..NC + DCB].copy_from_slice(&dd_lens);
    combined[NC + DCB..NC + DCB + LDC].copy_from_slice(&ldd_lens);
    combined[NC + DCB + LDC..].copy_from_slice(&rd_lens);

    let rle = rle_encode_table(&combined);
    let mut bd_freq = [0u32; BC];
    for &(sym, _, _) in &rle {
        bd_freq[sym as usize] += 1;
    }
    // Cap BD code lengths at 14 so we never hit the `Length == 15` escape nibble in `ReadTables`!
    let bd_lens = build_huffman_lengths(&bd_freq, 14);
    let bd_codes = build_canonical_codes(&bd_lens);

    let mut bw = BitWriter::with_capacity(tokens.len() + 256);

    // 1. Write BC = 20 4-bit code lengths (values strictly in 0..=14)
    for &l in &bd_lens {
        debug_assert!(l <= 14);
        bw.write_bits(l as u32, 4);
    }

    // 2. Write RLE-encoded 430-entry table
    for &(sym, ebits, eval) in &rle {
        let s = sym as usize;
        bw.write_bits(bd_codes[s], bd_lens[s]);
        if ebits > 0 {
            bw.write_bits(eval as u32, ebits);
        }
    }

    // 3. Write compressed tokens
    for &tok in tokens {
        match tok {
            Token::Literal(b) => {
                let s = b as usize;
                bw.write_bits(ld_codes[s], ld_lens[s]);
            }
            Token::RepeatLast => {
                bw.write_bits(ld_codes[257], ld_lens[257]);
            }
            Token::RepeatDist { slot, len } => {
                let ms = 258 + slot as usize;
                bw.write_bits(ld_codes[ms], ld_lens[ms]);
                let (lslot, lbits, lextra) = length_to_slot(len as usize);
                bw.write_bits(rd_codes[lslot], rd_lens[lslot]);
                if lbits > 0 {
                    bw.write_bits(lextra, lbits);
                }
            }
            Token::Match { len, dist } => {
                let bonus = dist_length_bonus(dist as usize);
                let raw_len = (len as usize) - bonus;
                let (lslot, lbits, lextra) = length_to_slot(raw_len);
                let ms = 262 + lslot;
                bw.write_bits(ld_codes[ms], ld_lens[ms]);
                if lbits > 0 {
                    bw.write_bits(lextra, lbits);
                }
                let (dslot, dbits, rem) = dist_to_slot(dist as usize);
                bw.write_bits(dd_codes[dslot], dd_lens[dslot]);
                if dbits > 0 {
                    if dbits >= 4 {
                        if dbits > 4 {
                            bw.write_bits(rem >> 4, dbits - 4);
                        }
                        let lo = (rem & 0xF) as usize;
                        bw.write_bits(ldd_codes[lo], ldd_lens[lo]);
                    } else {
                        bw.write_bits(rem, dbits);
                    }
                }
            }
        }
    }

    let (block_bytes, last_bits) = bw.finish();
    let bsize = block_bytes.len();
    debug_assert!(bsize > 0 && bsize < (1 << 24));

    let byte_count: u8 = if bsize <= 0xFF {
        1
    } else if bsize <= 0xFFFF {
        2
    } else {
        3
    };
    let mut flags: u8 = (last_bits - 1) & 0x07;
    flags |= ((byte_count - 1) & 0x03) << 3;
    flags |= 0x80; // TablePresent
    if is_last {
        flags |= 0x40; // LastBlockInFile
    }
    let checksum: u8 = 0x5A
        ^ flags
        ^ (bsize & 0xFF) as u8
        ^ ((bsize >> 8) & 0xFF) as u8
        ^ ((bsize >> 16) & 0xFF) as u8;

    out.push(flags);
    out.push(checksum);
    for k in 0..byte_count {
        out.push(((bsize >> (k * 8)) & 0xFF) as u8);
    }
    out.extend_from_slice(&block_bytes);
}

/// Find best LZ77 match at `pos`, returning `(best_len, best_dist, rep_slot_opt)`.
#[inline]
fn find_best_match(
    data: &[u8],
    pos: usize,
    head: &[u32],
    prev: &[u32],
    win_mask: usize,
    max_dist: usize,
    old_dist: &[usize; 4],
    last_len: usize,
    params: &Rar5CompressParams,
) -> (usize, usize, Option<u8>, bool) {
    let rem = data.len() - pos;
    if rem < 2 {
        return (0, 0, None, false);
    }
    let max_m = rem.min(MAX_LZ_MATCH);

    // 1. Check full repeat (OldDist[0], LastLength) first - costs just 1 Huffman symbol!
    let mut best_len = 0usize;
    let mut best_dist = 0usize;
    let mut best_rep: Option<u8> = None;
    let mut best_is_full_rep = false;

    if last_len >= 2 && old_dist[0] != 0 && old_dist[0] <= pos && old_dist[0] <= max_dist && rem >= last_len {
        let d0 = old_dist[0];
        if match_len_fast(data, pos - d0, pos, last_len) == last_len {
            best_len = last_len;
            best_dist = d0;
            best_is_full_rep = true;
            if best_len >= params.nice_len {
                return (best_len, best_dist, None, true);
            }
        }
    }

    // 2. Check all 4 LRU repeat distances (min length = 2 regardless of distance!)
    for (slot, &d) in old_dist.iter().enumerate() {
        if d == 0 || d > pos || d > max_dist {
            continue;
        }
        let mlen = match_len_fast(data, pos - d, pos, max_m);
        if mlen >= 2 {
            // Prefer repeat-dist match over normal match of equal length (and over shorter full-rep)
            let better = if best_is_full_rep {
                mlen > best_len + 1
            } else {
                mlen > best_len
            };
            if better {
                best_len = mlen;
                best_dist = d;
                best_rep = Some(slot as u8);
                best_is_full_rep = false;
                if best_len >= params.nice_len {
                    return (best_len, best_dist, best_rep, false);
                }
            }
        }
    }

    if rem < 4 {
        return (best_len, best_dist, best_rep, best_is_full_rep);
    }

    // 3. Walk 4-byte hash chain
    let h = hash4(data, pos);
    let mut cand = head[h];
    let min_pos = pos.saturating_sub(max_dist);
    let mut steps = params.max_chain;
    let prefix4 = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);

    while cand != NIL && steps > 0 {
        let c = cand as usize;
        if c < min_pos || c >= pos {
            break;
        }
        let dist = pos - c;
        let cand_prefix = u32::from_le_bytes([data[c], data[c + 1], data[c + 2], data[c + 3]]);
        if cand_prefix == prefix4 {
            // Check quick sentinel byte at best_len before scanning
            let min_req = 2 + dist_length_bonus(dist);
            let max_allowed = rem.min(MAX_LZ_MATCH + dist_length_bonus(dist));
            if best_len < max_allowed
                && (best_len < 4 || data[c + best_len] == data[pos + best_len])
            {
                let mlen = 4 + match_len_fast(data, c + 4, pos + 4, max_allowed - 4);
                if mlen >= min_req {
                    let threshold = if best_is_full_rep {
                        best_len + 2
                    } else if best_rep.is_some() {
                        best_len + 1
                    } else if best_len > 0 && dist > best_dist * 8 {
                        best_len + 1
                    } else {
                        best_len
                    };
                    if mlen > threshold || (mlen == best_len && best_rep.is_none() && !best_is_full_rep && dist < best_dist) {
                        best_len = mlen;
                        best_dist = dist;
                        best_rep = None;
                        best_is_full_rep = false;
                        if best_len >= params.nice_len {
                            break;
                        }
                    }
                }
            }
        }
        cand = prev[c & win_mask];
        steps -= 1;
    }

    (best_len, best_dist, best_rep, best_is_full_rep)
}

#[inline]
fn insert_hash(data: &[u8], pos: usize, head: &mut [u32], prev: &mut [u32], win_mask: usize) {
    if pos + 4 <= data.len() {
        let h = hash4(data, pos);
        prev[pos & win_mask] = head[h];
        head[h] = pos as u32;
    }
}

/// Compress `data` into a 100% compliant RAR5 v50 bitstream.
/// Returns `Some((compressed_bytes, comp_info_vint))` if compressed < raw, or `None` if Store is better.
pub fn compress_rar5_v50(data: &[u8], level: u32) -> Option<(Vec<u8>, u64)> {
    if data.len() < 32 || level == 0 {
        return None;
    }
    let params = params_for_level(level, data.len());
    let dict_size = params.dict_size;
    let win_mask = dict_size - 1;
    // Stay safely below dict_size - MAX_INC_LZ_MATCH (same rule as RARLAB packer)
    let max_dist = dict_size.saturating_sub(MAX_LZ_MATCH + 16);

    let mut head = vec![NIL; HASH_SIZE];
    let mut prev = vec![NIL; dict_size];

    let mut old_dist = [0usize; 4];
    let mut last_len = 0usize;

    let mut out = Vec::with_capacity(data.len() / 2 + 256);
    let mut tokens: Vec<Token> = Vec::with_capacity(params.block_uncomp / 2);
    let mut block_bytes_covered = 0usize;
    let mut pos = 0usize;

    while pos < data.len() {
        let (mut mlen, mut mdist, mut mrep, mut mfull) = find_best_match(
            data,
            pos,
            &head,
            &prev,
            win_mask,
            max_dist,
            &old_dist,
            last_len,
            &params,
        );

        insert_hash(data, pos, &mut head, &mut prev, win_mask);

        // Lazy matching on level >= 3: peek at pos+1 for a significantly longer match
        if params.lazy && mlen >= 3 && mlen < params.nice_len && pos + 1 < data.len() {
            let (nlen, ndist, nrep, nfull) = find_best_match(
                data,
                pos + 1,
                &head,
                &prev,
                win_mask,
                max_dist,
                &old_dist,
                last_len,
                &params,
            );
            let better_next = match nlen.cmp(&mlen) {
                Ordering::Greater => nlen >= mlen + 2 || (nlen == mlen + 1 && (nrep.is_some() || nfull || ndist < mdist / 4)),
                _ => false,
            };
            if better_next {
                tokens.push(Token::Literal(data[pos]));
                pos += 1;
                block_bytes_covered += 1;
                insert_hash(data, pos, &mut head, &mut prev, win_mask);
                mlen = nlen;
                mdist = ndist;
                mrep = nrep;
                mfull = nfull;
            }
        }

        if mlen >= 2 && (mfull || mrep.is_some() || mlen >= 2 + dist_length_bonus(mdist)) {
            if mfull {
                tokens.push(Token::RepeatLast);
            } else if let Some(slot) = mrep {
                let s = slot as usize;
                let d = old_dist[s];
                for j in (1..=s).rev() {
                    old_dist[j] = old_dist[j - 1];
                }
                old_dist[0] = d;
                last_len = mlen;
                tokens.push(Token::RepeatDist {
                    slot,
                    len: mlen as u16,
                });
            } else {
                old_dist[3] = old_dist[2];
                old_dist[2] = old_dist[1];
                old_dist[1] = old_dist[0];
                old_dist[0] = mdist;
                last_len = mlen;
                tokens.push(Token::Match {
                    len: mlen as u16,
                    dist: mdist as u32,
                });
            }

            // Insert skipped positions into hash chains (cap step work on huge runs for speed)
            let hash_limit = if params.lazy { mlen.min(128) } else { mlen.min(32) };
            for step in 1..hash_limit {
                insert_hash(data, pos + step, &mut head, &mut prev, win_mask);
            }
            pos += mlen;
            block_bytes_covered += mlen;
        } else {
            tokens.push(Token::Literal(data[pos]));
            pos += 1;
            block_bytes_covered += 1;
        }

        if block_bytes_covered >= params.block_uncomp || tokens.len() >= 192 * 1024 {
            let is_last = pos >= data.len();
            emit_rar5_block(&tokens, is_last, &mut out);
            tokens.clear();
            block_bytes_covered = 0;
            if out.len() >= data.len() {
                return None; // Incompressible: fall back to Method=0 Store
            }
        }
    }

    if !tokens.is_empty() {
        emit_rar5_block(&tokens, true, &mut out);
    }

    if out.len() >= data.len() {
        return None;
    }

    let comp_info = ((params.method as u64) << 7) | ((params.dict_power as u64) << 10);
    Some((out, comp_info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_and_dist_slot_roundtrip() {
        for len in 2..=MAX_LZ_MATCH {
            let (slot, lbits, extra) = length_to_slot(len);
            assert!(slot < RC);
            let dec = if slot < 8 {
                2 + slot
            } else {
                let lb = slot / 4 - 1;
                assert_eq!(lb as u8, lbits);
                2 + ((4 | (slot & 3)) << lb) + (extra as usize)
            };
            assert_eq!(dec, len, "len={len} slot={slot}");
        }
        for &dist in &[1usize, 2, 3, 4, 5, 6, 7, 8, 9, 16, 17, 32, 33, 64, 65, 256, 257, 4096, 8192, 8193, 65536, 262144, 262145, 1_000_000, 16_000_000] {
            let (slot, dbits, rem) = dist_to_slot(dist);
            assert!(slot < DCB);
            let mut dec = 1usize;
            if slot < 4 {
                dec += slot;
            } else {
                let db = slot / 2 - 1;
                assert_eq!(db as u8, dbits);
                dec += (2 | (slot & 1)) << db;
                dec += rem as usize;
            }
            assert_eq!(dec, dist, "dist={dist} slot={slot}");
        }
    }

    #[test]
    fn huffman_kraft_sum_exact() {
        let mut freqs = [0u32; NC];
        for i in 0..NC {
            freqs[i] = ((i * 37 + 13) % 97) as u32;
        }
        let lens = build_huffman_lengths(&freqs, 15);
        let kraft: u32 = lens.iter().filter(|&&l| l > 0).map(|&l| 1u32 << (15 - l)).sum();
        assert_eq!(kraft, 1u32 << 15);
    }
}
