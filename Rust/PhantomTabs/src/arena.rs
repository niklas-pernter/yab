//! Per-terminal identifiers for packed cells. Readers get immutable
//! prefixes and never need the live terminal or its reverse indexes.
use super::read;
use std::{collections::HashMap, sync::Arc};

type Key = [u64; 2];
type Cluster = Arc<[u32]>;
const MAX_CLUSTER: usize = 0x00ff_ffff;
const SLOTS: usize = 256;

#[derive(Clone, Copy, Default)]
struct Slot {
    key: Key,
    id: u16,
}

#[derive(Default)]
struct Index {
    styles: HashMap<Key, u16>,
    // Reverse lookup for cached rendition changes. Not copied into snapshots.
    keys: Vec<Key>,
    clusters: HashMap<Cluster, u32>,
    // Allocate only when the terminal first uses a nondefault style.
    cache: Option<Box<[Slot; SLOTS]>>,
}

fn cache_slot(key: Key) -> usize {
    let mixed =
        (key[0] ^ key[1].wrapping_mul(0x9e37_79b9_7f4a_7c15)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    (mixed >> (64 - SLOTS.trailing_zeros())) as usize
}

pub struct Arena {
    // Scratch for the parser's current batch. Render snapshots never copy it.
    pub(super) output: Vec<u64>,
    identity: Arc<()>,
    source: Option<Arc<()>>,
    index: Option<Index>,
    styles: usize,
    // Mirrors style IDs (one-based), including in read-only frame snapshots.
    blinking: Vec<bool>,
    style_limit: usize,
    cluster_limit: usize,
    clusters: Vec<Cluster>,
}

impl Arena {
    pub(super) fn new(styles: usize, clusters: usize) -> Self {
        Self {
            identity: Arc::new(()),
            source: None,
            index: Some(Index::default()),
            output: Vec::new(),
            styles: 0,
            blinking: Vec::new(),
            style_limit: styles.min(u16::MAX as usize),
            cluster_limit: clusters.min(MAX_CLUSTER),
            clusters: Vec::new(),
        }
    }

    fn snapshot(&self) -> Self {
        Self {
            identity: Arc::new(()),
            source: Some(self.identity.clone()),
            index: None,
            output: Vec::new(),
            styles: self.styles,
            blinking: self.blinking.clone(),
            style_limit: self.style_limit,
            cluster_limit: self.cluster_limit,
            clusters: self.clusters.clone(),
        }
    }

    fn belongs_to(&self, live: &Self) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| Arc::ptr_eq(source, &live.identity))
    }

    fn sync(&mut self, live: &Self) -> bool {
        if !self.belongs_to(live)
            || self.styles > live.styles
            || self.clusters.len() > live.clusters.len()
        {
            return false;
        }
        self.clusters
            .extend_from_slice(&live.clusters[self.clusters.len()..]);
        self.blinking
            .extend_from_slice(&live.blinking[self.styles..]);
        self.styles = live.styles;
        true
    }

    pub(super) fn blinks(&self, id: u16) -> bool {
        id != 0 && self.blinking.get(id as usize - 1) == Some(&true)
    }

    pub(super) fn key(&self, id: u16) -> Option<Key> {
        if id == 0 {
            return Some([0; 2]);
        }
        self.index.as_ref()?.keys.get(usize::from(id) - 1).copied()
    }

    pub(super) fn existing_style(&self, key: Key) -> Option<u16> {
        if key == [0; 2] {
            return Some(0);
        }
        let index = self.index.as_ref()?;
        let slot = index.cache.as_ref()?[cache_slot(key)];
        if slot.key == key {
            return Some(slot.id);
        }
        index.styles.get(&key).copied()
    }

    fn style(&mut self, key: Key) -> Option<u16> {
        if key == [0, 0] {
            return Some(0);
        }
        let index = self.index.as_mut()?;
        let cache = index
            .cache
            .get_or_insert_with(|| Box::new([Slot::default(); SLOTS]));
        let slot = &mut cache[cache_slot(key)];
        if slot.key == key {
            return Some(slot.id);
        }
        let id = if let Some(&id) = index.styles.get(&key) {
            id
        } else {
            if self.styles == self.style_limit {
                return None;
            }
            self.styles += 1;
            let id = self.styles as u16;
            index.styles.insert(key, id);
            index.keys.push(key);
            self.blinking
                .push((key[0] >> 52) as u8 & super::rendition::BLINK != 0);
            id
        };
        *slot = Slot { key, id };
        Some(id)
    }

    pub(super) fn intern(&mut self, scalars: &[u32]) -> u32 {
        let Some(index) = self.index.as_mut() else {
            return 0;
        };
        if let Some(&id) = index.clusters.get(scalars) {
            return id;
        }
        if self.clusters.len() >= self.cluster_limit
            || scalars.is_empty()
            || scalars.iter().any(|&s| char::from_u32(s).is_none())
        {
            return 0;
        }
        let id = self.clusters.len() as u32 + 1;
        let cluster = Cluster::from(scalars);
        self.clusters.push(cluster.clone());
        index.clusters.insert(cluster, id);
        id
    }

    pub(super) fn get(&self, id: u32) -> Option<&[u32]> {
        self.clusters
            .get(id.checked_sub(1)? as usize)
            .map(AsRef::as_ref)
    }
}

#[no_mangle]
pub extern "C" fn phantom_arena_new(styles: usize, clusters: usize) -> *mut Arena {
    Box::into_raw(Box::new(Arena::new(styles, clusters)))
}

#[no_mangle]
pub extern "C" fn phantom_arena_snapshot(source: &Arena) -> *mut Arena {
    Box::into_raw(Box::new(source.snapshot()))
}

/// # Safety
/// Release each owned arena exactly once, after its last scalar borrow.
#[no_mangle]
pub unsafe extern "C" fn phantom_arena_free(arena: *mut Arena) {
    if !arena.is_null() {
        drop(unsafe { Box::from_raw(arena) });
    }
}

/// # Safety
/// Both handles must be live, with exclusive access to the snapshot.
#[no_mangle]
pub unsafe extern "C" fn phantom_arena_sync(arena: *mut Arena, source: *const Arena) -> bool {
    if std::ptr::eq(arena, source) {
        return false;
    }
    unsafe { (&mut *arena).sync(&*source) }
}

#[no_mangle]
pub extern "C" fn phantom_arena_covers(arena: &Arena, source: &Arena) -> bool {
    arena.belongs_to(source)
        && arena.styles >= source.styles
        && arena.clusters.len() >= source.clusters.len()
}

#[no_mangle]
pub extern "C" fn phantom_arena_style(arena: &mut Arena, first: u64, second: u64) -> isize {
    arena.style([first, second]).map_or(-1, |id| id as isize)
}

/// # Safety
/// Lend count readable scalars. The arena copies new sequences once.
#[no_mangle]
pub unsafe extern "C" fn phantom_arena_intern(
    arena: &mut Arena,
    values: *const u32,
    count: usize,
) -> u32 {
    arena.intern(unsafe { read(values, count) })
}

#[no_mangle]
pub extern "C" fn phantom_arena_count(arena: &Arena) -> usize {
    arena.clusters.len()
}

#[repr(C)]
pub struct Scalars {
    values: *const u32,
    count: usize,
}

#[no_mangle]
pub extern "C" fn phantom_arena_cluster(arena: &Arena, id: u32) -> Scalars {
    match arena.get(id) {
        Some(values) => Scalars {
            values: values.as_ptr(),
            count: values.len(),
        },
        None => Scalars {
            values: std::ptr::null(),
            count: 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_slots_and_limits() {
        let mut arena = Arena::new(usize::MAX, 2);
        assert_eq!(arena.style([0, 0]), Some(0));
        for i in 1..=u16::MAX {
            assert_eq!(arena.style([0, i as u64]), Some(i));
        }
        assert_eq!(arena.style([1, 0]), None);
        // An evicted direct cache key remains in the full index.
        for i in 1..=u16::MAX {
            assert_eq!(arena.style([0, i as u64]), Some(i));
        }
        let mut accents = vec![101, 0x301];
        assert_eq!(arena.intern(&accents), 1);
        accents[1] = 0x302;
        assert_eq!(arena.intern(&accents), 2);
        assert_eq!(arena.intern(&[101, 0x301]), 1);
        assert_eq!(arena.intern(&[101, 0x303]), 0);
        assert_eq!(arena.get(0), None);
        assert_eq!(arena.get(1), Some([101, 0x301].as_slice()));
    }

    #[test]
    fn snapshots_extend_only_from_their_source_and_outlive_it() {
        let mut live = Arena::new(3, 4);
        assert_eq!(live.intern(&[]), 0);
        assert_eq!(live.intern(&[0xd800]), 0);
        assert_eq!(live.intern(&[0x1f1e9, 0x1f1ea]), 1);
        let mut image = live.snapshot();
        assert!(phantom_arena_covers(&image, &live));
        assert_eq!(live.style([1, 0]), Some(1));
        assert!(!phantom_arena_covers(&image, &live));
        assert_eq!(image.style([1, 0]), None);
        assert_eq!(image.style([0, 0]), Some(0));
        assert_eq!(image.intern(&[0x1f1e9, 0x1f1ea]), 0);
        assert_eq!(live.intern(&[65, 0x307]), 2);
        assert_eq!(image.get(2), None);
        assert!(image.sync(&live));
        assert!(image.sync(&live));
        assert!(phantom_arena_covers(&image, &live));
        assert_eq!(image.clusters.len(), 2);
        assert!(Arc::ptr_eq(&image.clusters[1], &live.clusters[1]));
        drop(live);
        let replacement = Arena::new(3, 4);
        assert!(!image.sync(&replacement));
        assert!(!phantom_arena_covers(&image, &replacement));
        assert_eq!(image.get(2), Some([65, 0x307].as_slice()));
    }
}
