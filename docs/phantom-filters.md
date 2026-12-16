# Shield conversion in Yab Phantom

Phantom reads the same subscriptions as Yab. The [Swift bridge](../Sources/Fast/PhantomFilters.swift)
passes their UTF-8 bytes and each source's end offset and trust flag in one
call. An empty source or a file without a final newline keeps its boundary.
Only Shield assigns trust, using the built-in subscription names.

## From text to WebKit

1. The [Rust compiler](../Rust/PhantomTabs/src/filters.rs) gathers cancellations
   across all sources before converting any rules. A cancellation can remove
   a hosts entry or a trusted navigation skip from another source.
2. [Network conversion](../Rust/PhantomTabs/src/filters/network.rs) distinguishes
   requests, frames and direct visits. It rejects unsupported options and
   unrestricted patterns that would block every page.
3. [Cosmetic conversion](../Rust/PhantomTabs/src/filters/cosmetic.rs) collects
   selectors in first-use order. It resolves site and subdomain exceptions
   before emitting site rules or the generic stylesheet.
4. The [list writer](../Rust/PhantomTabs/src/filters/render.rs) budgets for
   repeated exceptions and important rules in each part. It keeps generic
   hiding in separate lists and observes WebKit's universal action limit.
   An unrepresentable plan leaves the previous working lists installed.
5. Swift copies the lists, site names and trusted navigation candidates
   before releasing the Rust allocation. WebKit compiles and enforces the JSON.

The [navigation skip parser](../Rust/PhantomTabs/src/skip.rs) splits ASCII
rule options and steps. It indexes allowed and excluded host suffixes for
fresh and cached rules and returns candidate slots in rule order.
Exceptions disable only the matching step text. Rust handles query
extraction, decoding, fragments and HTTPS transforms. Swift handles
Unicode fallback, regular expressions, source trust and the final check
for an HTTP or HTTPS destination with a host.

Phantom sends the smallest JSON parts to WebKit first. Once WebKit has
read a part, Swift releases its string. Each compiled list goes back in
its original slot, so the same exceptions apply and generic hiding stays
at the end. If a compile fails, Shield removes the identifiers that
actually completed. It can still use the previous build.

The regular build and optional Chromium helper keep the Swift converter.
Phantom also uses it for inputs requiring Unicode handling beyond the ASCII
grammar. The current list schema is unchanged. An existing working profile
uses its cached build until an ordinary refresh or settings change rebuilds it.

## Verification

Set `SHIELD_LISTS` to a directory with the eight cached text files named
for [the subscriptions](../Sources/Fast/ShieldLists.swift), including
`easylist.txt` and `ublock-filters.txt`. Keep this directory outside Git.
The comparison requires the Rust result directly, so a fallback fails it.
It compares every JSON byte, list boundaries, counts, sorted hiding sites
and ordered navigation skips. The placement test loads a local page and
checks the actual WebKit behavior of an exception and an important block.

```sh
YAB_SHIELD_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomFilterTests|FiltersTests|FiltersPlacementTests|ShieldSkipTests'
./build.sh phantom
python3 -B evals/phantom/filters.py "build/Yab Phantom.app" "$SHIELD_LISTS"
```

The [app check](../evals/phantom/filters.py) creates an isolated test profile,
waits for the built-in list and copies only the selected fixtures. It requests
a local rebuild and checks source coverage, background execution, the active
rule count and the attached lists. It quits the test process and removes
the profile it created. Pass
`--settle 4` to delay the rebuild by four seconds.

## Measurements

In an optimized Phantom test executable, the previous path used Rust
line scanning and partitioning with Swift conversion. The new path used
the Rust converter, including input packing and copying the result to Swift.
The byte comparison warmed both paths. Five timed samples then alternated
which path ran first. File access and WebKit compilation were outside the
timer.

| Conversion path | Five samples in milliseconds | Median |
| --- | --- | --- |
| Previous | 1,108, 1,121, 1,105, 1,128, 1,157 | 1,121 ms |
| Rust | 107, 96, 99, 100, 98 | 99 ms |

All eight cached subscriptions and the built-in rules produced identical
output. The three lists represented 260,586 rules before counting
repeated tails, including 3,770 exceptions. The compilers skipped 7,144
lines and omitted no rules for the budget. Neither the subscription files
nor profiles are part of the repository. Their contents can change over time.

The signed app comparison used the previous Phantom build from `fce2ac7`
and this change on the same Mac. Each row shows a median across three
fresh profiles per build, alternating which app ran first. The second
set waited four seconds before rebuilding. The total is Shield's timed
conversion and WebKit compilation, before installation. The check also
verified that WebKit received all three lists. CPU time and sampled peak
physical footprint cover the app process through the final status check.
Memory was sampled roughly every 20 ms and can vary with other launch work.

| Rebuild | Measure | Previous | Rust |
| --- | --- | ---: | ---: |
| Immediately | Conversion | 1,136 ms | 122 ms |
| Immediately | Total | 4,565 ms | 3,554 ms |
| Immediately | App CPU time | 4,792 ms | 3,755 ms |
| Immediately | Peak footprint | 728 MiB | 679 MiB |
| After four seconds | Conversion | 1,131 ms | 125 ms |
| After four seconds | Total | 4,599 ms | 3,583 ms |
| After four seconds | App CPU time | 5,203 ms | 4,160 ms |
| After four seconds | Peak footprint | 905 MiB | 676 MiB |

An earlier Rust version compiled in source order and held every JSON
string until the last part finished. The immediate rebuild peaked at
891 MiB in that trial. The smaller-first order and earlier release keep
the same list boundaries and contents. These measurements cover a local
subscription rebuild. They do not measure ordinary page loads, battery
life or Speedometer.
