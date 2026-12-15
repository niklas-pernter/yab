#!/bin/bash
# Build both sides with the same optimizer. Leave the scanner and ring
# enabled for the baseline so only the two parser changes vary.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=build/phantom-scheduling/terminal-compare
scratch=.build/dev-optimized
target="$(uname -m)-apple-macosx15.4"
mkdir -p "$out"
if [ "${1:-}" != --skip-build ]; then
    archive="$(scripts/phantom-rust)"
    overlay="$(python3 -B scripts/phantom-terminal.py "$scratch")"
    python3 - "$overlay" "$out/before.json" <<'PY'
import json
import sys
from pathlib import Path

overlay = json.loads(Path(sys.argv[1]).read_text())
keep = {"CircularList.swift", "ByteRunScanner.swift"}
overlay["roots"] = [r for r in overlay["roots"] if Path(r["name"]).name in keep]
assert len(overlay["roots"]) == len(keep)
Path(sys.argv[2]).write_text(json.dumps(overlay))
PY
    list="$(find "$scratch/out" -path "*/$(uname -m)/SwiftTerm.SwiftFileList" -print -quit)"
    test -s "$list" || { echo 'Build Phantom first.' >&2; exit 1; }
    for mode in before after; do
        dir="$out/$mode"
        mkdir -p "$dir"
        config="$overlay"
        if [ "$mode" = before ]; then config="$PWD/$out/before.json"; fi
        xcrun swiftc -swift-version 6 -O -whole-module-optimization -target "$target" \
            -module-name SwiftTerm -parse-as-library -I Rust/PhantomTabs/include \
            -vfsoverlay "$config" -emit-module -emit-module-path "$dir/SwiftTerm.swiftmodule" \
            -emit-object @"$list" -o "$dir/SwiftTerm.o"
        symbols="$(nm -u "$dir/SwiftTerm.o" | awk '/^_phantom_/ { print $1 }' | sort)"
        expected="_phantom_ring _phantom_scan"
        if [ "$mode" = after ]; then expected="_phantom_csi $expected _phantom_status"; fi
        if [ "$(echo "$symbols" | paste -sd ' ' -)" != "$expected" ]; then
            echo "Unexpected SwiftTerm imports for $mode: $symbols" >&2
            exit 1
        fi
        xcrun swiftc -O -target "$target" -I "$dir" -I Rust/PhantomTabs/include \
            "$dir/SwiftTerm.o" "$archive" evals/phantom/terminal-buffer.swift -o "$dir/test"
        "$dir/test" > "$dir/replay.txt"
    done
    cmp "$out/before/replay.txt" "$out/after/replay.txt"
fi
if [ "${1:-}" = --build-only ]; then exit 0; fi
for mode in before after after before; do
    echo "$mode"
    "$out/$mode/test" --measure
done
