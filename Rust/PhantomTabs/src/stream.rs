//! SwiftTerm lends the parser's current run. The scanner returns a byte
//! boundary and never stores the slice or interprets command contents.
use super::read;

// Both ordinary text and cached SGR changes must give the host the same
// complete slice and ASCII prefix, even for partial UTF-8 at a read boundary.
#[inline]
pub(super) fn print_span(bytes: &[u8]) -> (usize, usize) {
    let ascii = scan::<3>(bytes, 0);
    let length = if matches!(bytes.get(ascii), Some(128..)) {
        ascii + 1 + scan::<0>(&bytes[ascii + 1..], 0)
    } else {
        ascii
    };
    (length, ascii)
}

pub(super) fn scan<const MODE: u8>(bytes: &[u8], value: u8) -> usize {
    const ONES: u64 = 0x0101010101010101;
    const HIGH: u64 = 0x8080808080808080;
    let matches = |b: u8| match MODE {
        1 => b >= 128,
        2 => b < 32 || b == value,
        3 => !(32..128).contains(&b),
        _ => b < 32,
    };
    let (chunks, tail) = bytes.as_chunks::<8>();
    for (i, chunk) in chunks.iter().enumerate() {
        let w = u64::from_ne_bytes(*chunk);
        let x = w ^ (ONES * value as u64);
        let possible = match MODE {
            1 => w & HIGH,
            2 => ((w.wrapping_sub(ONES * 32) & !w) | (x.wrapping_sub(ONES) & !x)) & HIGH,
            // A high byte or an underflow below space ends plain ASCII.
            3 => (w | w.wrapping_sub(ONES * 32)) & HIGH,
            _ => w.wrapping_sub(ONES * 32) & !w & HIGH,
        };
        if possible != 0 {
            if let Some(at) = chunk.iter().position(|&b| matches(b)) {
                return i * 8 + at;
            }
        }
    }
    bytes.len() - tail.len() + tail.iter().position(|&b| matches(b)).unwrap_or(tail.len())
}

/// # Safety
/// Borrow count readable bytes. Modes: C0, non-ASCII, C0 or a delimiter.
#[no_mangle]
pub unsafe extern "C" fn phantom_scan(data: *const u8, count: usize, mode: u8, value: u8) -> usize {
    let bytes = unsafe { read(data, count) };
    match mode {
        0 => scan::<0>(bytes, value),
        1 => scan::<1>(bytes, value),
        _ => scan::<2>(bytes, value),
    }
}

#[repr(C)]
#[derive(Debug, Default, PartialEq)]
pub struct Ring {
    slot: usize,
    pub(super) head: usize,
    pub(super) count: usize,
}

// An append into a full ring reuses its oldest row. A trim never consumes
// more than is retained. Cell objects and their image lifetimes stay local.
#[no_mangle]
pub extern "C" fn phantom_ring(
    head: usize,
    count: usize,
    capacity: usize,
    append: bool,
    trim: usize,
) -> Ring {
    if capacity == 0 || head >= capacity || count > capacity {
        return Ring {
            slot: 0,
            head: 0,
            count: 0,
        };
    }
    let advance = |n: usize| {
        if n >= capacity - head {
            n - (capacity - head)
        } else {
            head + n
        }
    };
    if append {
        let full = count == capacity;
        Ring {
            slot: advance(count),
            head: if full { advance(1) } else { head },
            count: if full { count } else { count + 1 },
        }
    } else {
        let drop = trim.min(count);
        Ring {
            slot: head,
            head: advance(drop),
            count: count - drop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_scalar_boundaries_in_unaligned_and_partial_runs() {
        let mut buf = [b'a'; 100];
        for mode in 0..4 {
            for pos in 0..buf.len() {
                for byte in [0, 1, 27, 31, 32, 59, 127, 128, 255] {
                    buf[pos] = byte;
                    for skip in 0..=8 {
                        let bytes = &buf[skip..];
                        let expected = bytes
                            .iter()
                            .position(|&b| match mode {
                                0 => b < 32,
                                1 => b >= 128,
                                2 => b < 32 || b == 59,
                                _ => !(32..128).contains(&b),
                            })
                            .unwrap_or(bytes.len());
                        let actual = if mode == 3 {
                            scan::<3>(bytes, 0)
                        } else {
                            unsafe { phantom_scan(bytes.as_ptr(), bytes.len(), mode, 59) }
                        };
                        assert_eq!(actual, expected);
                    }
                    buf[pos] = b'a';
                }
            }
        }
    }
    #[test]
    fn scrollback_rollover_and_trim_preserve_capacity() {
        for cap in 1..32 {
            let mut ring = Ring {
                slot: 0,
                head: 0,
                count: 0,
            };
            let mut lines = vec![0; cap];
            for n in 0..cap * 5 {
                ring = phantom_ring(ring.head, ring.count, cap, true, 0);
                lines[ring.slot] = n;
                assert_eq!(lines[ring.head], (n + 1).saturating_sub(cap));
            }
            for trim in 0..=cap + 1 {
                let cut = phantom_ring(ring.head, ring.count, cap, false, trim);
                assert_eq!(cut.count, cap.saturating_sub(trim));
                assert_eq!(cut.head, (ring.head + cap.min(trim)) % cap);
            }
        }
    }
}
