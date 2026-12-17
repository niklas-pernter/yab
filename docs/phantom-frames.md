# Preview caching in Yab Phantom

A switch can show the last matching frame while WebKit paints the live
page. All stages share one [Rust cache](../Rust/PhantomTabs/src/frames.rs)
and one byte budget. Each entry has an owner ID and a token for this
specific surface. Swift retains the native image, URL and tab references.
No URL, page contents or surface pointer crosses this interface. The
cache is in memory only, including private pages.

## First frame and refresh timing

The [stage planner](../Rust/PhantomTabs/src/stage.rs) tracks each opening
by tab ID. A second window can open a tab without consuming the first
window’s marker. When waking a tab, a matching saved frame takes
precedence. An ordinary switch can hold the previous surface until
WebKit paints the destination. The native view checks the current owner
before it can take a picture.

Scroll updates move a single refresh deadline. Rust waits for the page
to settle and spaces captures at least two seconds apart. A different
tab, an unfinished reveal or a preview still on screen prevents that
timer from capturing another page. Swift checks playback, inspection
and the page’s data store before asking WebKit for pixels.

## Appearance and playback

Each WebKit page runs one toolbar color probe at a time. Rust merges
pending requests and retries a blocked follow-up after two seconds.
Navigation retires old replies. A detached or covered window keeps one
appearance refresh for when it becomes visible. Hiding the window drops
pending toolbar samples while preserving the departing tab's preview.
These decisions leave screenshots and exports independent.

The floating player checks visible captions every 200 ms during playback
and once per second while paused. An outstanding read moves the next
wake to its timeout. A reply restores the cadence, and a seek discards
text from the old playhead. Playback progress and subtitle selection
have independent tickets.

## Ownership and asynchronous work

- Rust admits one pending capture per owner. An unanswered request can
  be replaced after four seconds. WebKit can reuse a matching capture
  for two seconds. The stage reserves a capture before yielding to the
  main queue. Before invoking WebKit, on reply and before storing pixels,
  Swift rechecks the request token, URL, size, zoom, magnification and
  available scroll position. A detached view keeps the stage's original
  scale and appearance.
- Switches and finished thumbnail reads in one main queue turn share a
  budget pass. The latest window still alive supplies the nearby tabs.
  Rust reads the last two departures from the window's recent list
  directly and finds the nearest awake neighbors of each visible tab.
  Detached surfaces share a timer. A quarter second after the first
  eligible detach, one residency pass checks all idle surfaces. If that
  surface reappears, the next pending deadline takes its place.
- Swift compares URLs. Rust checks viewport dimensions, backing scale,
  zoom, magnification, appearance and scroll. A reopened page has no
  document position yet. Only the explicit reopen path can ignore the
  address, zoom and scroll for that frame.
- Transferring a frame to a Back entry or a reopened tab preserves its
  token, display count and outstanding thumbnail reads. A late thumbnail
  cannot deliver pixels for an owner that lost the frame.
- The core keeps the newest frames first. It protects the three most
  recent frames, nearby destinations and displayed pages from reduction.
  A pending half-size conversion reserves a quarter of the original
  allocation. On completion the core checks whether the same frame can
  still change and reapplies the budget using the aligned allocation.
- Pressure can reclaim invisible frames. A warning keeps the newest two
  and any frames on screen. Critical pressure cancels pending captures
  and retains only visible frames. An evicted item cannot be reinserted
  by an old conversion callback.

## Native memory

The core computes eviction, reduction and residency together. It emits
at most one action per surface. Swift reports successful memory transitions
back to Rust, so the next pass can skip unchanged surfaces. The latest
two positions have priority. Other unoccupied surfaces can stay resident
within half the budget. The kernel can reclaim volatile surfaces.

A read still checks the kernel before using an unseen surface. If the
previous state was empty, making a surface nonvolatile cannot restore
its pixels. Phantom removes that entry immediately. A displayed surface
and one currently being copied are protected from volatility changes.

## Reproduction

Use Xcode and the Phantom toolchain from this checkout. Both live
checks launch disposable profiles with local pages. Keep the test
window visible during rendering measurements.

```sh
YAB_FRAME_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --jobs 6 --no-parallel --filter 'PageStillsTests|PhantomFrameTests'
./build.sh phantom
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/frames.py "build/Yab Phantom.app"
python3 -B evals/phantom/render.py "build/Yab Phantom.app" --restored 488
```

## Cache maintenance measurements

The optimized test rotates 24 real IOSurfaces from oldest to newest.
The frames are already reduced. The budget keeps twelve of them
nonvolatile. Both implementations start with the same order, dimensions
and byte limit. The reference rebuilds the arrays for both Rust passes
and applies the previous residency policy to every surface. The new
version promotes one token and applies the returned changes. Each
comparison verifies the kernel's final state for every image.

| Per maintenance pass | Previous | Persistent cache |
| --- | ---: | ---: |
| Requests to change memory state | 24 | 2 |
| Main-thread CPU in microseconds | 17.14 | 1.36 |

Each run used two warmups and 24 timed batches of 24 promotions,
alternating execution order. The table reports the median of three
run medians on December 15, 2026. A pass with no change requested no
memory transitions. This comparison excludes capture, scaling, page
rendering and drawing. A kernel failure or reclaimed surface invalidates
the timing sample.

## Signed WebKit builds

The switch workload used 24 loaded local pages and 488 sleepers. Each
launch switched from an anchor to 23 destinations twice. Both passes
checked page identity, a painted reveal and the unchanged set of sleepers.
A cover measures when the preview layer attaches, or the live reveal on
a miss. It does not measure physical display time or interactivity.

| Per build | Yab Dev 202612141530 | Phantom 202612151701 |
| --- | ---: | ---: |
| First visit, median live reveal | 76.83 ms | 73.98 ms |
| Revisit, median cover | 76.20 ms | 0.49 ms |
| Revisit, median live reveal | 76.20 ms | 39.24 ms |
| Revisit hits | 0/23 | 23/23 |
| Retained previews and memory | 12 at 246.47 MiB | 24 at 169.45 MiB |

This single pair on December 16 compares a saved pre-Rust development
build with Phantom. It includes all intervening changes. The original
24-page opening timer polled every half second. Its 0.69 seconds cannot
be compared directly with a page load event.

A separate comparison used six successful runs per build across
December 15 and 16, against the immediately preceding Phantom at
`7557c38`. One additional baseline run timed out loading and was repeated.
Both builds served all 138 revisits and retained 169.45 MiB. The pooled
median time to a preview went from 0.335 to 0.29 ms. Live reveal was
slower, from 77.86 to 88.00 ms on first visits and from 35.37 to 39.01 ms
on revisits. The first-visit median varied from 72.62 to 115.93 ms on the
new build, mostly in the wait for WebKit. The faster maintenance pass does
not establish faster rendering.

The 96 MiB pressure check kept nine previews using 96,917,760 bytes.
Six were reduced. A warning retained two, critical pressure retained
zero, and capture resumed afterward. All 192 sleepers stayed asleep.
