//! One index per WebKit extension controller. Swift filters by profile and
//! private access before lending us IDs. No URLs or retained host objects.
use super::{
    browser::IdWrapper,
    read,
    runtime::{moves, Job},
};
use std::collections::{hash_map::Entry, HashMap};

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    window: Id,
    tab: Id,
    link: bool,
}

#[derive(Clone, Copy)]
struct Home {
    window: Id,
    index: usize,
    slot: usize,
}

#[derive(Default)]
struct Placement {
    rows: HashMap<Id, Vec<Id>>,
    homes: HashMap<Id, Home>,
}

impl Placement {
    fn new(claims: &[Claim]) -> Self {
        let mut next = Self {
            homes: HashMap::with_capacity(claims.len()),
            ..Self::default()
        };
        // A popout can also appear among its parent's outside pages.
        // Give popouts first choice, then respect the original row order.
        for link in [true, false] {
            for (slot, c) in claims.iter().enumerate().filter(|(_, c)| c.link == link) {
                if let Entry::Vacant(entry) = next.homes.entry(c.tab) {
                    let row = next.rows.entry(c.window).or_default();
                    entry.insert(Home {
                        window: c.window,
                        index: row.len(),
                        slot,
                    });
                    row.push(c.tab);
                }
            }
        }
        next
    }
}

const CLOSE: u8 = 1;
const OPEN: u8 = 2;
const MOVE: u8 = 3;
const ACTIVATE: u8 = 4;
const CHANGE: u8 = 5;

#[repr(C)]
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Event {
    tab: Id,
    window: Id,
    previous: Id,
    index: usize,
    slot: usize,
    properties: usize,
    kind: u8,
    from: bool,
    to: bool,
}

// Detach each delivery. A synchronous WebKit callback can change the
// index again or generate property notifications during delivery.
#[repr(C)]
pub struct Events {
    data: *mut Event,
    count: usize,
    row: bool,
}

impl Events {
    fn detach(events: Vec<Event>, row: bool) -> Self {
        let count = events.len();
        Self {
            data: Box::into_raw(events.into_boxed_slice()).cast(),
            count,
            row,
        }
    }
}

#[derive(Default)]
pub struct Extensions {
    placed: Placement,
    previous: Vec<Claim>,
    row: bool,
    switches: HashMap<Id, (Option<Id>, Option<Id>)>,
    changes: HashMap<Id, usize>,
}

impl Extensions {
    fn place(&mut self, order: &[Id], claims: &[Claim]) -> Vec<Event> {
        if self.previous == claims && (!claims.is_empty() || self.placed.homes.is_empty()) {
            return Vec::new();
        }
        let next = Placement::new(claims);
        let mut events = Vec::new();
        for tab in self.placed.homes.keys() {
            if !next.homes.contains_key(tab) {
                events.push(Event {
                    kind: CLOSE,
                    tab: *tab,
                    ..Event::default()
                });
            }
        }
        let mut jobs = Vec::new();
        for &window in order {
            let Some(now) = next.rows.get(&window) else {
                continue;
            };
            let before = self.placed.rows.get(&window).map_or(&[][..], Vec::as_slice);
            if now == before {
                continue;
            }
            for &tab in now {
                let old = self.placed.homes.get(&tab);
                if old.is_some_and(|old| old.window == window) {
                    continue;
                }
                let slot = next.homes[&tab].slot;
                let mut event = Event {
                    kind: OPEN,
                    tab,
                    slot,
                    window,
                    ..Event::default()
                };
                if let Some(old) = old {
                    event.kind = MOVE;
                    event.previous = old.window;
                    event.index = old.index;
                }
                events.push(event);
            }
            // Reordering is measured only among survivors. A transfer uses
            // its absolute old position instead, as required by WebKit.
            if !before.is_empty() {
                jobs.resize(before.len(), Job::default());
                let count = moves(before, now, &mut jobs);
                for job in &jobs[..count] {
                    events.push(Event {
                        kind: MOVE,
                        tab: job.id,
                        window,
                        previous: window,
                        index: job.slot,
                        slot: next.homes[&job.id].slot,
                        ..Event::default()
                    });
                }
            }
        }
        self.previous.clear();
        self.previous.extend_from_slice(claims);
        self.placed = next;
        events
    }

    fn close(&mut self, window: Id) {
        self.switches.remove(&window);
        if let Some(ids) = self.placed.rows.remove(&window) {
            for tab in ids {
                self.placed.homes.remove(&tab);
            }
        }
        // A previously shadowed duplicate may now have a different owner.
        self.previous.clear();
    }

    fn activate(&mut self, window: Id, old: Option<Id>, new: Option<Id>) {
        let from = self.switches.get(&window).map_or(old, |s| s.0);
        if from == new {
            self.switches.remove(&window);
        } else {
            self.switches.insert(window, (from, new));
        }
    }

    fn drain(&mut self, order: &[Id]) -> (bool, Vec<Event>) {
        let mut events = Vec::with_capacity(self.switches.len() + self.changes.len());
        if !self.switches.is_empty() {
            for &window in order {
                if let Some((old, new)) = self.switches.remove(&window) {
                    events.push(Event {
                        kind: ACTIVATE,
                        window,
                        previous: old.unwrap_or_default(),
                        tab: new.unwrap_or_default(),
                        from: old.is_some(),
                        to: new.is_some(),
                        ..Event::default()
                    });
                }
            }
            self.switches.clear();
        }
        for (tab, properties) in self.changes.drain() {
            events.push(Event {
                kind: CHANGE,
                tab,
                properties,
                ..Event::default()
            });
        }
        (std::mem::take(&mut self.row), events)
    }
}

#[no_mangle]
pub extern "C" fn phantom_ext_new() -> *mut Extensions {
    Box::into_raw(Box::default())
}

/// # Safety
/// Return a live controller index once, after its last use.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_free(index: *mut Extensions) {
    drop(Box::from_raw(index));
}

/// # Safety
/// The unmodified delivery is returned once, after all readers finish.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_release(events: Events) {
    drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
        events.data,
        events.count,
    )));
}

/// # Safety
/// Exclusive live controller, eligible claims grouped in window order,
/// and a unique ordered list of every current window. Release the result.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_place(
    index: *mut Extensions,
    order: *const Id,
    n: usize,
    claims: *const Claim,
    count: usize,
) -> Events {
    Events::detach((*index).place(read(order, n), read(claims, count)), false)
}

/// # Safety
/// Lend the index exclusively for this operation.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_close(index: *mut Extensions, window: IdWrapper) {
    (*index).close(window.bytes);
}

/// # Safety
/// Lend the index and an independent output ID for the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_home(
    index: *const Extensions,
    tab: IdWrapper,
    window: *mut Id,
) -> bool {
    let Some(home) = (*index).placed.homes.get(&tab.bytes) else {
        return false;
    };
    *window = home.window;
    true
}

/// # Safety
/// Lend the index and an independent count. Copy the borrowed IDs
/// before mutating the index, invoking callbacks or releasing it.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_tabs(
    index: *const Extensions,
    window: IdWrapper,
    count: *mut usize,
) -> *const Id {
    let ids = (*index)
        .placed
        .rows
        .get(&window.bytes)
        .map_or(&[][..], Vec::as_slice);
    *count = ids.len();
    ids.as_ptr()
}

/// # Safety
/// Lend a live, exclusive index. A read with mark=false never clears the flag.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_row(index: *mut Extensions, mark: bool) -> bool {
    (*index).row |= mark;
    (*index).row
}

/// # Safety
/// Lend a live, exclusive index. Nil IDs are distinct from zero UUIDs.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_activate(
    index: *mut Extensions,
    window: IdWrapper,
    old: IdWrapper,
    from: bool,
    new: IdWrapper,
    to: bool,
) {
    (*index).activate(
        window.bytes,
        from.then_some(old.bytes),
        to.then_some(new.bytes),
    );
}

/// # Safety
/// Lend a live, exclusive index.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_changed(
    index: *mut Extensions,
    tab: IdWrapper,
    properties: usize,
) {
    let core = &mut *index;
    *core.changes.entry(tab.bytes).or_default() |= properties;
}

/// # Safety
/// Exclusive live index and n window IDs in delivery order. Release the result.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_drain(
    index: *mut Extensions,
    order: *const Id,
    n: usize,
) -> Events {
    let (row, events) = (*index).drain(read(order, n));
    Events::detach(events, row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(window: u8, tab: u8) -> Claim {
        Claim {
            window: [window; 16],
            tab: [tab; 16],
            link: false,
        }
    }

    #[test]
    fn link_priority_and_duplicate_ownership_survive_unfollow() {
        let mut index = Extensions::default();
        let order = [[1; 16], [2; 16], [3; 16]];
        let link = Claim {
            link: true,
            ..claim(3, 7)
        };
        let claims = [claim(1, 7), claim(1, 6), claim(1, 6), claim(2, 6), link];
        let first = index.place(&order, &claims);
        assert_eq!(
            first.iter().map(|e| (e.kind, e.slot)).collect::<Vec<_>>(),
            [(OPEN, 1), (OPEN, 4)]
        );
        assert_eq!(index.placed.homes[&[7; 16]].window, order[2]);
        assert!(index.place(&order, &claims).is_empty());
        index.close(order[2]);
        assert!(!index.placed.homes.contains_key(&[7; 16]));
        let moved = index.place(&order[..2], &claims[..4]);
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].kind, moved[0].slot), (OPEN, 0));
        assert_eq!(index.placed.rows[&order[0]], [[7; 16], [6; 16]]);
        index.close(order[1]);
        assert_eq!(index.place(&order[..1], &[]).len(), 2);
        assert!(index.placed.homes.is_empty());
    }

    #[test]
    fn close_then_open_and_survivor_moves_before_cross_window_transfer() {
        let mut index = Extensions::default();
        let order = [[1; 16], [2; 16]];
        index.place(
            &order,
            &[
                claim(1, 1),
                claim(1, 2),
                claim(1, 3),
                claim(1, 4),
                claim(2, 5),
            ],
        );
        let events = index.place(
            &order,
            &[
                claim(1, 4),
                claim(1, 6),
                claim(1, 2),
                claim(2, 3),
                claim(2, 5),
            ],
        );
        let summary: Vec<_> = events
            .iter()
            .map(|e| (e.kind, e.tab[0], e.previous[0], e.index))
            .collect();
        assert_eq!(
            summary,
            [
                (CLOSE, 1, 0, 0),
                (OPEN, 6, 0, 0),
                (MOVE, 2, 1, 0),
                (MOVE, 4, 1, 1),
                (MOVE, 3, 1, 2)
            ]
        );
        assert_eq!(index.placed.homes[&[3; 16]].window, order[1]);
        index.close(order[0]);
        assert_eq!(index.placed.rows[&order[1]], [[3; 16], [5; 16]]);
    }

    #[test]
    fn activation_uses_first_origin_even_if_absent_and_drops_switch_backs() {
        let mut index = Extensions::default();
        let [a, b, c] = [1, 2, 3].map(|n| [n; 16]);
        index.activate(a, None, Some(b));
        index.activate(a, Some(b), Some([0; 16]));
        index.activate(b, Some(a), Some(c));
        index.activate(b, Some(c), Some(a));
        index.activate(c, Some(a), None);
        index.row = true;
        let (row, events) = index.drain(&[c, b, a]);
        assert!(row);
        assert_eq!(events.len(), 2);
        assert_eq!(
            (events[0].window, events[0].from, events[0].to),
            (c, true, false)
        );
        assert_eq!(
            (
                events[1].window,
                events[1].from,
                events[1].to,
                events[1].tab
            ),
            (a, false, true, [0; 16])
        );
        assert_eq!(index.drain(&[a]), (false, vec![]));
    }

    #[test]
    fn callbacks_cannot_mutate_the_delivery_being_read() {
        unsafe {
            let core = phantom_ext_new();
            let tab = || IdWrapper { bytes: [0; 16] };
            phantom_ext_changed(core, tab(), 1);
            phantom_ext_changed(core, tab(), 4);
            let first = phantom_ext_drain(core, std::ptr::null(), 0);
            phantom_ext_changed(core, tab(), 2);
            let next = phantom_ext_drain(core, std::ptr::null(), 0);
            phantom_ext_free(core);
            assert_eq!((first.count, next.count), (1, 1));
            assert_eq!(((*first.data).properties, (*next.data).properties), (5, 2));
            phantom_ext_release(first);
            phantom_ext_release(next);
        }
    }
}
