use crate::bitstream::BitWriter;
use crate::error::{Error, Result};

#[cfg(feature = "alloc")]
use alloc::vec;
#[cfg(feature = "alloc")]
use alloc::vec::Vec;

/// Which match parser to run. All three share one bitstream format, so any of
/// them decodes with the same `depack`. `Optimal` needs the `alloc` feature
/// (whole-file DP); `Lazy`/`Greedy` are streaming and always available.
///
/// - `Optimal` — best ratio, O(n) memory, slowest on repetitive data.
/// - `Lazy`    — ~1% worse ratio, O(window) memory, much faster.
/// - `Greedy`  — ~2% worse ratio, O(window) memory, fastest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parser {
    Optimal,
    Lazy,
    Greedy,
}

impl Default for Parser {
    fn default() -> Self {
        DEFAULT_PARSER
    }
}

/// Compile-time default honoring the legacy feature flags: with `alloc` and no
/// override it is `Optimal`; the flags pick a streaming parser (and are the only
/// way to choose one in an `alloc`-less `no_std` build).
#[cfg(feature = "legacy-greedy")]
const DEFAULT_PARSER: Parser = Parser::Greedy;
#[cfg(all(not(feature = "legacy-greedy"), feature = "lazy-parsing"))]
const DEFAULT_PARSER: Parser = Parser::Lazy;
#[cfg(all(
    not(feature = "legacy-greedy"),
    not(feature = "lazy-parsing"),
    feature = "alloc"
))]
const DEFAULT_PARSER: Parser = Parser::Optimal;
#[cfg(all(
    not(feature = "legacy-greedy"),
    not(feature = "lazy-parsing"),
    not(feature = "alloc")
))]
const DEFAULT_PARSER: Parser = Parser::Lazy;

const HASH_BITS: u32 = 16;
const HASH_SIZE: usize = 1 << HASH_BITS;
const WINDOW_SIZE: usize = 1 << 16;

/// Work memory is exactly the hash head table + the chain `prev` table; nothing
/// else is scratched through it (the optimal parser's DP allocates separately).
pub const WORKMEM_WORDS: usize = HASH_SIZE + WINDOW_SIZE;
pub const WORKMEM_BYTES: usize = WORKMEM_WORDS * 4;
const WINDOW_MASK: usize = WINDOW_SIZE - 1;
const NIL: u32 = u32::MAX;
const MAX_CHAIN: usize = 96;
const MAX_MATCH: usize = 4096;

const MIN_LAZY: usize = 4;

#[cfg(feature = "alloc")]
const TOP_K: usize = 64;

/// Optimal parser walks the hash chain deeper than greedy/lazy to feed the
/// DP more (offs, len) options. Each extra candidate is one DP transition.
#[cfg(feature = "alloc")]
const MAX_CHAIN_OPTIMAL: usize = 256;

/// γ-encoded raw_len boundaries: cost of long match changes only across these
/// values, so we enumerate them in the DP rather than every single length.
#[cfg(feature = "alloc")]
const RAW_LEN_BOUNDARIES: [usize; 13] =
    [2, 3, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191];

pub trait ProgressCallback {
    /// Return `false` to abort compression.
    fn on_progress(&mut self, insize: usize, inpos: usize, outpos: usize) -> bool;
}

impl<F> ProgressCallback for F
where
    F: FnMut(usize, usize, usize) -> bool,
{
    fn on_progress(&mut self, insize: usize, inpos: usize, outpos: usize) -> bool {
        self(insize, inpos, outpos)
    }
}

#[inline]
pub fn max_packed_size(input_len: usize) -> usize {
    input_len + input_len / 8 + 64
}

#[inline]
pub fn workmem_size(_input_len: usize) -> usize {
    WORKMEM_BYTES
}

#[inline]
pub fn workmem_words(_input_len: usize) -> usize {
    WORKMEM_WORDS
}

#[inline]
fn hash3(b0: u8, b1: u8, b2: u8) -> usize {
    let h = (b0 as u32) | ((b1 as u32) << 8) | ((b2 as u32) << 16);
    (h.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

#[inline]
fn penalty_for(offs: usize) -> usize {
    if offs >= 32_000 {
        2
    } else if offs >= 1280 {
        1
    } else if offs < 128 {
        2
    } else {
        0
    }
}

fn max_encodable_len(offs: usize, raw_len: usize) -> usize {
    if raw_len == 0 || offs == 0 {
        return 0;
    }
    if raw_len == 1 {
        return if offs <= 15 { 1 } else { 0 };
    }
    if offs < 1280 {
        return raw_len;
    }
    if offs < 32_000 {
        return if raw_len >= 3 { raw_len } else { 0 };
    }
    if raw_len >= 4 {
        raw_len
    } else {
        0
    }
}

/// Compress with the compile-time default parser ([`Parser::default`]).
pub fn pack(
    src: &[u8],
    dst: &mut [u8],
    workmem: &mut [u32],
    cb: Option<&mut dyn ProgressCallback>,
) -> Result<usize> {
    pack_with(src, dst, workmem, Parser::default(), cb)
}

/// Compress with an explicit [`Parser`]. All parsers emit the same bitstream
/// format, so the choice only trades compression ratio against speed/memory.
pub fn pack_with(
    src: &[u8],
    dst: &mut [u8],
    workmem: &mut [u32],
    parser: Parser,
    cb: Option<&mut dyn ProgressCallback>,
) -> Result<usize> {
    if workmem.len() < WORKMEM_WORDS {
        return Err(Error::OutputTooSmall);
    }
    if src.is_empty() {
        return Ok(0);
    }
    if dst.len() < max_packed_size(src.len()) {
        return Err(Error::OutputTooSmall);
    }

    let (head, rest) = workmem.split_at_mut(HASH_SIZE);
    let (prev, _) = rest.split_at_mut(WINDOW_SIZE);
    head.fill(NIL);

    let mut w = BitWriter::new(dst);
    w.write_byte(src[0])?;

    match parser {
        #[cfg(feature = "alloc")]
        Parser::Optimal => pack_body_optimal(&mut w, src, head, prev, cb)?,
        #[cfg(not(feature = "alloc"))]
        Parser::Optimal => return Err(Error::OutputTooSmall),
        Parser::Lazy => pack_body_lazy(&mut w, src, head, prev, cb)?,
        Parser::Greedy => pack_body_greedy(&mut w, src, head, prev, cb)?,
    }

    // end-of-stream: 110 + 0x00
    w.write_bit(1)?;
    w.write_bit(1)?;
    w.write_bit(0)?;
    w.write_byte(0)?;

    w.finish()
}

fn insert(src: &[u8], pos: usize, head: &mut [u32], prev: &mut [u32]) {
    if pos + 2 >= src.len() {
        return;
    }
    let h = hash3(src[pos], src[pos + 1], src[pos + 2]);
    prev[pos & WINDOW_MASK] = head[h];
    head[h] = pos as u32;
}

fn match_length(src: &[u8], pos: usize, cand: usize, max_len: usize) -> usize {
    // Word-at-a-time: compare 8 bytes per step and locate the first differing
    // byte via XOR + trailing_zeros. `src` is immutable input, so this is
    // bit-for-bit identical to a byte loop even when the match overlaps
    // (offs < len) — both index the original buffer, never reconstructed data.
    let mut l = 0;
    while l + 8 <= max_len {
        let a = u64::from_le_bytes(src[pos + l..pos + l + 8].try_into().unwrap());
        let b = u64::from_le_bytes(src[cand + l..cand + l + 8].try_into().unwrap());
        let diff = a ^ b;
        if diff != 0 {
            return l + (diff.trailing_zeros() / 8) as usize;
        }
        l += 8;
    }
    while l < max_len && src[pos + l] == src[cand + l] {
        l += 1;
    }
    l
}

fn emit_match(
    w: &mut BitWriter<'_>,
    offs: usize,
    len: usize,
    r0: &mut i64,
    lwm: &mut u32,
) -> Result<()> {
    if len == 1 {
        debug_assert!((1..=15).contains(&offs));
        w.write_bit(1)?;
        w.write_bit(1)?;
        w.write_bit(1)?;
        for i in (0..4).rev() {
            w.write_bit(((offs >> i) & 1) as u32)?;
        }
        *lwm = 0;
        return Ok(());
    }

    if *lwm == 0 && (offs as i64) == *r0 {
        w.write_bit(1)?;
        w.write_bit(0)?;
        w.write_gamma(2)?;
        w.write_gamma(len as u32)?;
        *lwm = 1;
        return Ok(());
    }

    if (2..=3).contains(&len) && (1..=127).contains(&offs) {
        w.write_bit(1)?;
        w.write_bit(1)?;
        w.write_bit(0)?;
        let b = ((offs as u32) << 1) | ((len as u32) - 2);
        w.write_byte(b as u8)?;
        *r0 = offs as i64;
        *lwm = 1;
        return Ok(());
    }

    let penalty = penalty_for(offs);
    debug_assert!(len >= 2 + penalty, "encoder picked unencodable match");
    let bias: u32 = if *lwm == 0 { 3 } else { 2 };
    let raw_offs_gamma = ((offs >> 8) as u32) + bias;
    let raw_len = (len - penalty) as u32;

    w.write_bit(1)?;
    w.write_bit(0)?;
    w.write_gamma(raw_offs_gamma)?;
    w.write_byte((offs & 0xff) as u8)?;
    w.write_gamma(raw_len)?;
    *r0 = offs as i64;
    *lwm = 1;
    Ok(())
}

// ===========================================================================
// Greedy parser (v0; opt-in via `legacy-greedy` feature)
// ===========================================================================

fn pack_body_greedy(
    w: &mut BitWriter<'_>,
    src: &[u8],
    head: &mut [u32],
    prev: &mut [u32],
    mut cb: Option<&mut dyn ProgressCallback>,
) -> Result<()> {
    let mut pos: usize = 1;
    let mut r0: i64 = -1;
    let mut lwm: u32 = 0;

    let cb_step = (src.len() / 32).max(4096);
    let mut next_cb = cb_step.min(src.len());

    while pos < src.len() {
        if let Some(c) = cb.as_deref_mut() {
            if pos >= next_cb {
                if !c.on_progress(src.len(), pos, w.position()) {
                    return Err(Error::Aborted);
                }
                next_cb = pos + cb_step;
            }
        }

        let (best_offs, best_len) = find_match(src, pos, head, prev, r0, lwm);

        if best_len == 0 {
            insert(src, pos, head, prev);
            w.write_bit(0)?;
            w.write_byte(src[pos])?;
            lwm = 0;
            pos += 1;
            continue;
        }

        emit_match(w, best_offs, best_len, &mut r0, &mut lwm)?;
        for k in 0..best_len {
            insert(src, pos + k, head, prev);
        }
        pos += best_len;
    }
    Ok(())
}

fn find_match(
    src: &[u8],
    pos: usize,
    head: &[u32],
    prev: &[u32],
    r0: i64,
    lwm: u32,
) -> (usize, usize) {
    let mut best_offs = 0usize;
    let mut best_len = 0usize;
    let max_len = MAX_MATCH.min(src.len() - pos);

    if lwm == 0 && r0 > 0 && (r0 as usize) <= pos {
        let cand = pos - r0 as usize;
        let l = match_length(src, pos, cand, max_len);
        if l >= 2 {
            best_len = l;
            best_offs = r0 as usize;
        }
    }

    if pos + 3 > src.len() {
        return (best_offs, best_len);
    }

    let h = hash3(src[pos], src[pos + 1], src[pos + 2]);
    let mut cur = head[h];
    let mut chain = MAX_CHAIN;

    while cur != NIL && chain > 0 {
        chain -= 1;
        let cand = cur as usize;
        if cand >= pos {
            break;
        }
        let offs = pos - cand;
        if offs > WINDOW_SIZE - 1 {
            break;
        }
        let raw = match_length(src, pos, cand, max_len);
        let usable = max_encodable_len(offs, raw);
        if usable > best_len {
            best_len = usable;
            best_offs = offs;
            if usable >= MAX_MATCH {
                break;
            }
        }
        cur = prev[cand & WINDOW_MASK];
    }

    (best_offs, best_len)
}

// ===========================================================================
// Lazy parser (v1-A; opt-in via `lazy-parsing` feature)
// ===========================================================================

struct Pending {
    pos: usize,
    offs: usize,
    len: usize,
    lwm_at_emit: u32,
    r0_at_emit: i64,
}

fn pack_body_lazy(
    w: &mut BitWriter<'_>,
    src: &[u8],
    head: &mut [u32],
    prev: &mut [u32],
    mut cb: Option<&mut dyn ProgressCallback>,
) -> Result<()> {
    let mut pos: usize = 1;
    let mut r0: i64 = -1;
    let mut lwm: u32 = 0;
    let mut pending: Option<Pending> = None;

    let cb_step = (src.len() / 32).max(4096);
    let mut next_cb = cb_step.min(src.len());

    while pos < src.len() {
        if let Some(c) = cb.as_deref_mut() {
            if pos >= next_cb {
                if !c.on_progress(src.len(), pos, w.position()) {
                    return Err(Error::Aborted);
                }
                next_cb = pos + cb_step;
            }
        }

        let (cur_offs, cur_len) = find_match(src, pos, head, prev, r0, lwm);

        if let Some(p) = pending.take() {
            if cur_len > p.len {
                w.write_bit(0)?;
                w.write_byte(src[p.pos])?;
                r0 = p.r0_at_emit;
                lwm = 0;
                insert(src, pos, head, prev);
                pending = Some(Pending {
                    pos,
                    offs: cur_offs,
                    len: cur_len,
                    lwm_at_emit: 0,
                    r0_at_emit: r0,
                });
                pos += 1;
                continue;
            }
            r0 = p.r0_at_emit;
            lwm = p.lwm_at_emit;
            emit_match(w, p.offs, p.len, &mut r0, &mut lwm)?;
            for k in 1..p.len {
                insert(src, p.pos + k, head, prev);
            }
            pos = p.pos + p.len;
            continue;
        }

        if cur_len >= MIN_LAZY {
            insert(src, pos, head, prev);
            pending = Some(Pending {
                pos,
                offs: cur_offs,
                len: cur_len,
                lwm_at_emit: lwm,
                r0_at_emit: r0,
            });
            pos += 1;
        } else if cur_len > 0 {
            insert(src, pos, head, prev);
            emit_match(w, cur_offs, cur_len, &mut r0, &mut lwm)?;
            for k in 1..cur_len {
                insert(src, pos + k, head, prev);
            }
            pos += cur_len;
        } else {
            insert(src, pos, head, prev);
            w.write_bit(0)?;
            w.write_byte(src[pos])?;
            lwm = 0;
            pos += 1;
        }
    }

    if let Some(p) = pending {
        r0 = p.r0_at_emit;
        lwm = p.lwm_at_emit;
        emit_match(w, p.offs, p.len, &mut r0, &mut lwm)?;
    }
    Ok(())
}

// ===========================================================================
// Optimal parser (v2; default — needs `alloc`)
// ===========================================================================

#[cfg(feature = "alloc")]
#[inline]
fn gamma_bits(v: u32) -> u32 {
    debug_assert!(v >= 2);
    2 * (31 - v.leading_zeros())
}

#[cfg(feature = "alloc")]
const ACT_LIT: u32 = 0;
#[cfg(feature = "alloc")]
const ACT_MATCH: u32 = 1;

/// Bounded Pareto K — number of (cost, R0) entries kept per (i, lwm). Each
/// state keeps the K best-cost entries that have *distinct* R0 values, so the
/// DP can explore "slightly more expensive path that sets up a better R0
/// chain". O-01 originally chose K=1; v2.2 bumps to 2.
#[cfg(feature = "alloc")]
const K_BEST: usize = 2;

/// Pack `(kind, offs, len, src_lwm, src_entry)` into a single u32:
///   bit 0       = kind (literal vs match)
///   bit 1       = the lwm we came from
///   bit 2       = which Pareto entry of the predecessor we came from
///   bits 3..16  = len (13 bits, up to 8191)
///   bits 16..32 = offs (16 bits, up to 65535 — matches WINDOW_SIZE)
#[cfg(feature = "alloc")]
#[inline]
fn pack_action(kind: u32, offs: u32, len: u32, src_lwm: u32, src_entry: u32) -> u32 {
    debug_assert!(kind < 2);
    debug_assert!(src_lwm < 2);
    debug_assert!(src_entry < K_BEST as u32);
    debug_assert!(len < (1 << 13));
    debug_assert!(offs < (1 << 16));
    kind | (src_lwm << 1) | (src_entry << 2) | (len << 3) | (offs << 16)
}

#[cfg(feature = "alloc")]
#[inline]
fn unpack_action(a: u32) -> (u32, u32, u32, u32, u32) {
    let kind = a & 1;
    let src_lwm = (a >> 1) & 1;
    let src_entry = (a >> 2) & 1;
    let len = (a >> 3) & 0x1FFF;
    let offs = a >> 16;
    (kind, offs, len, src_lwm, src_entry)
}

/// Maintain a K-best-by-cost list at one state's entry slot. If `new_r0`
/// matches an existing entry, replace only if cheaper; otherwise insert into
/// the cost ranking, evicting the worst entry.
#[cfg(feature = "alloc")]
fn try_update(
    f: &mut [u32; K_BEST],
    r0_at: &mut [u32; K_BEST],
    pick: &mut [u32; K_BEST],
    new_cost: u32,
    new_r0: u32,
    new_pick: u32,
) {
    for slot in 0..K_BEST {
        if r0_at[slot] == new_r0 && f[slot] != u32::MAX {
            if new_cost < f[slot] {
                f[slot] = new_cost;
                pick[slot] = new_pick;
            }
            return;
        }
    }
    // r0 is new; rank by cost (slot 0 best, slot 1 second-best).
    if new_cost < f[0] {
        f[1] = f[0];
        r0_at[1] = r0_at[0];
        pick[1] = pick[0];
        f[0] = new_cost;
        r0_at[0] = new_r0;
        pick[0] = new_pick;
    } else if new_cost < f[1] {
        f[1] = new_cost;
        r0_at[1] = new_r0;
        pick[1] = new_pick;
    }
}

/// Walk the hash chain at `pos` and store the top-K (offs, len) candidates by
/// *encodable* length, sorted descending. Returns the count.
///
/// Assumes the chain contains only positions strictly less than `pos`
/// (incremental insertion during forward DP). Bucket overflow beyond
/// `MAX_CHAIN` truncates rather than skipping by index.
#[cfg(feature = "alloc")]
fn find_match_all(
    src: &[u8],
    pos: usize,
    head: &[u32],
    prev: &[u32],
    out: &mut [(u32, u32); TOP_K],
) -> usize {
    let mut count: usize = 0;
    let max_len = MAX_MATCH.min(src.len() - pos);

    if pos + 3 > src.len() {
        return 0;
    }

    let h = hash3(src[pos], src[pos + 1], src[pos + 2]);
    let mut cur = head[h];
    let mut chain = MAX_CHAIN_OPTIMAL;

    while cur != NIL && chain > 0 {
        chain -= 1;
        let cand = cur as usize;
        if cand >= pos {
            break;
        }
        let offs = pos - cand;
        if offs > WINDOW_SIZE - 1 {
            break;
        }

        // Prune once the top-K is full: a candidate can only enter if its
        // encodable length beats the current smallest kept length. Since
        // `usable ≤ raw`, `raw` must reach `min_len + 1`; if the byte at index
        // `min_len` already differs (or `min_len` is past `max_len`) then
        // `raw ≤ min_len` and `insert_top_k` would drop it anyway — skip the
        // full `match_length`. Bit-for-bit identical to never pruning, and only
        // active on long chains (the highly-repetitive slow path).
        if count == TOP_K {
            let min_len = out[TOP_K - 1].1 as usize;
            if min_len >= max_len || src[pos + min_len] != src[cand + min_len] {
                cur = prev[cand & WINDOW_MASK];
                continue;
            }
        }

        let raw = match_length(src, pos, cand, max_len);
        let usable = max_encodable_len(offs, raw);
        if usable >= 2 || (usable == 1 && offs <= 15) {
            insert_top_k(out, &mut count, offs as u32, usable as u32);
            if usable >= MAX_MATCH {
                break;
            }
        }
        cur = prev[cand & WINDOW_MASK];
    }

    count
}

/// Insert `(offs, len)` into the descending-sorted top-K array. `count` is the
/// current number of entries (≤ TOP_K). Smaller-length entries get pushed out
/// when the array is full.
#[cfg(feature = "alloc")]
fn insert_top_k(out: &mut [(u32, u32); TOP_K], count: &mut usize, offs: u32, len: u32) {
    // Linear insertion sort; TOP_K is tiny.
    if *count < TOP_K {
        out[*count] = (offs, len);
        *count += 1;
    } else if out[TOP_K - 1].1 >= len {
        return;
    } else {
        out[TOP_K - 1] = (offs, len);
    }
    // Bubble up.
    let mut i = *count - 1;
    while i > 0 && out[i].1 > out[i - 1].1 {
        out.swap(i, i - 1);
        i -= 1;
    }
}

#[cfg(feature = "alloc")]
fn pack_body_optimal(
    w: &mut BitWriter<'_>,
    src: &[u8],
    head: &mut [u32],
    prev: &mut [u32],
    mut cb: Option<&mut dyn ProgressCallback>,
) -> Result<()> {
    let n = src.len();
    if n < 2 {
        return Ok(());
    }

    // Forward DP with bounded K=2 Pareto on (cost, R0).
    //
    // Per (i, lwm) we keep K_BEST entries, each {cost, r0, pick} ranked by
    // cost. Different R0 values across entries allow the DP to carry forward
    // "slightly more expensive but R0-better" alternatives, so a downstream
    // R0-repeat chain that saves more than the extra cost stays reachable.
    //
    // Memory: `pick` is the only O(n) table (16 bytes/i) — the backtrace needs
    // every position. `f`/`r0_at` are read at `i` and written no farther than
    // `i + MAX_MATCH`, so a ring of `win = MAX_MATCH + 1` slots suffices; each
    // slot is cleared right after its position is consumed, before it aliases
    // `pos + win`. Total ≈ 16 bytes/i + ~256KB constant (was 48 bytes/i).
    let win = (MAX_MATCH + 1).min(n + 1);
    let mut f: Vec<[[u32; K_BEST]; 2]> = vec![[[u32::MAX; K_BEST]; 2]; win];
    let mut pick: Vec<[[u32; K_BEST]; 2]> = vec![[[0u32; K_BEST]; 2]; n + 1];
    let mut r0_at: Vec<[[u32; K_BEST]; 2]> = vec![[[u32::MAX; K_BEST]; 2]; win];
    f[1][0][0] = 0;
    // r0_at[1][0][0] stays u32::MAX → no R0 yet.

    let mut cands: [(u32, u32); TOP_K] = [(0, 0); TOP_K];
    let cb_step = (n / 32).max(4096);
    let mut next_cb = cb_step.min(n);

    for i in 1..n {
        if let Some(c) = cb.as_deref_mut() {
            if i >= next_cb {
                if !c.on_progress(n, i, w.position()) {
                    return Err(Error::Aborted);
                }
                next_cb = i + cb_step;
            }
        }

        let nc = find_match_all(src, i, head, prev, &mut cands);

        for lwm_in in 0..2u32 {
            for src_entry in 0..K_BEST as u32 {
                let base = f[i % win][lwm_in as usize][src_entry as usize];
                if base == u32::MAX {
                    continue;
                }
                let r0_in = r0_at[i % win][lwm_in as usize][src_entry as usize];

                // Literal: cost 9, → (i+1, 0). R0 unchanged.
                let new_pick = pack_action(ACT_LIT, 0, 1, lwm_in, src_entry);
                try_update(
                    &mut f[(i + 1) % win][0],
                    &mut r0_at[(i + 1) % win][0],
                    &mut pick[i + 1][0],
                    base.saturating_add(9),
                    r0_in,
                    new_pick,
                );

                // R0-repeat: only from (lwm=0) with valid R0. cost = 4 + γ(len).
                // → (i+len, 1). R0 unchanged.
                if lwm_in == 0 && r0_in != u32::MAX {
                    let r0v = r0_in as usize;
                    if r0v >= 1 && r0v <= i {
                        let cand_pos = i - r0v;
                        let r0_max = match_length(src, i, cand_pos, MAX_MATCH.min(n - i));
                        if r0_max >= 2 {
                            for &raw_target in &RAW_LEN_BOUNDARIES {
                                if raw_target < 2 || raw_target > r0_max {
                                    continue;
                                }
                                let len = raw_target;
                                let c = base.saturating_add(4 + gamma_bits(len as u32));
                                let target = i + len;
                                let new_pick =
                                    pack_action(ACT_MATCH, r0_in, len as u32, lwm_in, src_entry);
                                try_update(
                                    &mut f[target % win][1],
                                    &mut r0_at[target % win][1],
                                    &mut pick[target][1],
                                    c,
                                    r0_in,
                                    new_pick,
                                );
                            }
                            if !RAW_LEN_BOUNDARIES.contains(&r0_max) {
                                let len = r0_max;
                                let c = base.saturating_add(4 + gamma_bits(len as u32));
                                let target = i + len;
                                let new_pick =
                                    pack_action(ACT_MATCH, r0_in, len as u32, lwm_in, src_entry);
                                try_update(
                                    &mut f[target % win][1],
                                    &mut r0_at[target % win][1],
                                    &mut pick[target][1],
                                    c,
                                    r0_in,
                                    new_pick,
                                );
                            }
                        }
                    }
                }

                for &(offs_u, max_len_u) in cands[..nc].iter() {
                    let offs = offs_u as usize;
                    let max_len = max_len_u as usize;
                    if max_len == 0 {
                        continue;
                    }

                    // Tiny: → (i+1, 0). R0 unchanged.
                    if offs <= 15 {
                        let c = base.saturating_add(7);
                        let new_pick = pack_action(ACT_MATCH, offs_u, 1, lwm_in, src_entry);
                        try_update(
                            &mut f[(i + 1) % win][0],
                            &mut r0_at[(i + 1) % win][0],
                            &mut pick[i + 1][0],
                            c,
                            r0_in,
                            new_pick,
                        );
                    }

                    // Short: → (i+len, 1). R0 = offs.
                    if offs <= 127 && max_len >= 2 {
                        let c = base.saturating_add(11);
                        let new_pick = pack_action(ACT_MATCH, offs_u, 2, lwm_in, src_entry);
                        try_update(
                            &mut f[(i + 2) % win][1],
                            &mut r0_at[(i + 2) % win][1],
                            &mut pick[i + 2][1],
                            c,
                            offs_u,
                            new_pick,
                        );
                        if max_len >= 3 {
                            let new_pick = pack_action(ACT_MATCH, offs_u, 3, lwm_in, src_entry);
                            try_update(
                                &mut f[(i + 3) % win][1],
                                &mut r0_at[(i + 3) % win][1],
                                &mut pick[i + 3][1],
                                c,
                                offs_u,
                                new_pick,
                            );
                        }
                    }

                    // Long: → (i+len, 1). R0 = offs. γ-bit boundaries + max_raw.
                    let penalty = penalty_for(offs);
                    let min_long = penalty + 2;
                    if max_len >= min_long {
                        let bias: u32 = if lwm_in == 0 { 3 } else { 2 };
                        let offs_g_bits = gamma_bits(((offs >> 8) as u32) + bias);
                        let const_part = 2 + offs_g_bits + 8;
                        let max_raw = max_len - penalty;

                        for &raw_target in &RAW_LEN_BOUNDARIES {
                            if raw_target < 2 || raw_target > max_raw {
                                continue;
                            }
                            let len = raw_target + penalty;
                            let c = base
                                .saturating_add(const_part)
                                .saturating_add(gamma_bits(raw_target as u32));
                            let target = i + len;
                            let new_pick =
                                pack_action(ACT_MATCH, offs_u, len as u32, lwm_in, src_entry);
                            try_update(
                                &mut f[target % win][1],
                                &mut r0_at[target % win][1],
                                &mut pick[target][1],
                                c,
                                offs_u,
                                new_pick,
                            );
                        }
                        if !RAW_LEN_BOUNDARIES.contains(&max_raw) && max_raw >= 2 {
                            let len = max_raw + penalty;
                            let c = base
                                .saturating_add(const_part)
                                .saturating_add(gamma_bits(max_raw as u32));
                            let target = i + len;
                            let new_pick =
                                pack_action(ACT_MATCH, offs_u, len as u32, lwm_in, src_entry);
                            try_update(
                                &mut f[target % win][1],
                                &mut r0_at[target % win][1],
                                &mut pick[target][1],
                                c,
                                offs_u,
                                new_pick,
                            );
                        }
                    }
                }
            }
        }

        insert(src, i, head, prev);

        // Position `i` is fully consumed; recycle its window slot so it can
        // represent `i + win`. No transition writes `i + win` until step `i+1`
        // (a max-length match from `i+1` reaches exactly `i + MAX_MATCH = i +
        // win - 1`), so clearing here is always before the next writer. `pick`
        // is full-length and never recycled — the backtrace still needs it.
        f[i % win] = [[u32::MAX; K_BEST]; 2];
        r0_at[i % win] = [[u32::MAX; K_BEST]; 2];
    }

    // Backtrace: pick the best entry across (lwm, entry_idx) at position n.
    let mut best_lwm = 0u32;
    let mut best_entry = 0u32;
    let mut best_cost = u32::MAX;
    for (lwm, row) in f[n % win].iter().enumerate().take(2) {
        for (e, &cost) in row.iter().enumerate().take(K_BEST) {
            if cost < best_cost {
                best_cost = cost;
                best_lwm = lwm as u32;
                best_entry = e as u32;
            }
        }
    }
    let mut pos = n;
    let mut lwm = best_lwm;
    let mut entry_idx = best_entry;
    // Store the packed `pick` word verbatim (4 bytes/action) and decode at emit
    // time — emit only needs (kind, offs, len). Halves backtrace memory vs a
    // (u32,u32,u32) tuple (e.g. ~240MB → ~80MB on a 20MB literal-heavy file).
    let mut actions: Vec<u32> = Vec::with_capacity(n);
    while pos > 1 {
        let act = pick[pos][lwm as usize][entry_idx as usize];
        let (_, _, len, src_lwm, src_entry) = unpack_action(act);
        actions.push(act);
        pos -= len as usize;
        lwm = src_lwm;
        entry_idx = src_entry;
    }
    actions.reverse();

    // Emit. emit_match folds the R0-repeat encoding when (lwm=0, offs=R0).
    let mut r0: i64 = -1;
    let mut lwm: u32 = 0;
    let mut p: usize = 1;
    for &act in actions.iter() {
        let (kind, offs, len, _, _) = unpack_action(act);
        if kind == ACT_LIT {
            w.write_bit(0)?;
            w.write_byte(src[p])?;
            lwm = 0;
            p += 1;
        } else {
            emit_match(w, offs as usize, len as usize, &mut r0, &mut lwm)?;
            p += len as usize;
        }
    }
    Ok(())
}
