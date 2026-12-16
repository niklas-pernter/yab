# The command field in Yab Phantom

[Browser](../Sources/Fast/Browser.swift) collects eligible tabs, places,
actions, settings and suggestions. It calls the
[Rust field code](../Rust/PhantomTabs/src/field.rs) through
[page names](../Sources/Fast/PhantomField.swift) and the
[command catalog](../Sources/Fast/Query.swift).

The [result planner](../Rust/PhantomTabs/src/offers.rs) ranks actions,
keeps the inline completion during trimming, and pairs a jump into
another space with at most one local copy of that destination. It merges
web results behind open tabs and bookmarks. Exact commands move to the
top while Return keeps its own selection. The
[bridge](../Sources/Fast/PhantomOffers.swift) assigns temporary integer
keys using native URL and string comparisons. The planner receives
keys, scores and flags, and returns positions in the original lists.

## What is reused between keystrokes

* Swift checks window membership, private mode, shared pins, the active
  tab, sealed agents and split eligibility before lending any tab records
  to Rust. Each tab owns one record. A changed label, title, saved title
  or URL replaces it on the next search. A replacement tab starts empty
  even if it inherits the same ID. Rust stores word starts and the
  displayed address. It ranks up to three results in this space and
  three elsewhere, retaining input order on ties. A name match outside
  those six still suppresses inline completion. A URL substring alone
  does not.
* During an ASCII edit, the [open tab matcher](../Rust/PhantomTabs/src/query_walk.rs)
  remembers which names and addresses failed to match. Extending a word
  skips those checks on unchanged records. Each pass still ranks the
  current tabs by space and last use. Editing an earlier character,
  switching privacy modes or closing the field releases this state.
  The matcher retains neither the query text nor a reference to any tab.
* The first bookmark query maps words to positions in the tree. Swift
  assigns a shared number to bookmarks with the same normalized URL.
  [Rust](../Rust/PhantomTabs/src/saved_field.rs) intersects word prefixes
  in blocks of 64 positions. It excludes open pages, keeps the first
  matching title for each address and flags duplicate history results.
  Changes to the tree release this index immediately. The bookmark
  library retains its separate substring search.
* The standard and expanded command catalogs are built on demand.
  One call scores titles, keywords, exact names, layout phrases and
  feedback requests. Swift checks availability and current window
  names such as the selected folder. The Actions list reuses those
  scores. Executing a command still follows its existing menu handler.

The fast path accepts ASCII queries after lowercasing. For mixed titles,
Swift supplies the ASCII prefix of each Unicode word, stopping before
the first non-ASCII character. This lets “caf” match “Café” without
turning “δelta” into “elta”. Swift handles other queries, international
address substrings and commands with non-ASCII spellings. The indexes
live in memory and store no query log.

## Checking the result

Run the Rust tests and the Phantom Swift tests, including
`PhantomSearchTests`, `FieldSpaceURLTests`, `PrivateNormalWindowTests`
and `MenuCommandCatalogTests`. Compare signed bundles from the same
checkout before and after the change.

```sh
python3 -B evals/phantom/search.py "path/to/previous.app" "build/Yab Phantom.app" --runs 4
```

Each launch restores the same 512 synthetic tabs in a fresh profile.
Only the two pages in the active split are awake. Search suggestions
from the network are disabled. The script compares result text, URLs,
inline completion and the selected lead for 13 inputs, including exact
commands and an accented query. It also checks that typing leaves the
same 510 tabs asleep.

The existing `box cost` probe measures main-thread CPU inside the field
setter. The first “r” includes lazy initialization. The next 156 edits
cover all prefixes of seven queries, repeated three times. The clock
excludes keyboard delivery, layout after the setter returns, drawing
and WebKit page loading.

## Signed app comparison on December 15, 2026

The baseline was Phantom at `8c03801`. Both apps were optimized arm64
builds on the same Mac. Four paired runs per workload alternated which
app went first. Each cell below gives the median of the four per-launch
statistics, in milliseconds of main-thread CPU. Compilation had finished.

| 512 tabs | Statistic | Previous | With Rust search |
| --- | --- | ---: | ---: |
| No bookmarks | First search | 8.17 | 6.97 |
| No bookmarks | Median edit | 4.40 | 2.51 |
| No bookmarks | 95th percentile edit | 5.48 | 2.85 |
| 2,048 bookmarks | First search | 17.14 | 14.65 |
| 2,048 bookmarks | Median edit | 8.52 | 2.66 |
| 2,048 bookmarks | 95th percentile edit | 11.89 | 4.83 |

Median edit CPU fell 43% and 69% respectively. One run without bookmarks
was slower on the first search (10.01 ms versus 8.43 ms). That launch
also had the smallest improvement on later edits (4.03 ms versus
4.37 ms). All four pairs are included. Two earlier pairs measured while
Swift was building showed 41% and 65% lower median edit CPU.

Every pair agreed on the 13 result sets and kept the same tabs asleep.
The separate `evals/phantom/terminals.py` run found changing titles from
16 real PTYs running synthetic jobs. No jobs restarted while closing
96 sleeping web tabs or moving the workspace between windows. Closing
two terminals left the other 14 jobs updating.
