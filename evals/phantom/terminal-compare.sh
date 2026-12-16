#!/bin/bash
# Keep the same pinned SwiftTerm, Rust parsers and compiler settings on
# both sides. Compare status storage by default, printing with --grid,
# screen edits with --screen, row scrolling with --scroll, resize with --resize
# or text rendering and extraction with --paint.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=build/phantom-scheduling/terminal-compare
reference=--reference-store
measure=--measure
testing=()
if [ "${1:-}" = --paint ]; then
    shift
    out="$out-paint"
    reference=--reference-paint
    measure=--paint
    testing=(-enable-testing)
elif [ "${1:-}" = --scroll ]; then
    shift
    out="$out-scroll"
    reference=--reference-scroll
    measure=--scroll
elif [ "${1:-}" = --resize ]; then
    shift
    out="$out-resize"
    reference=--reference-resize
    measure=--resize
elif [ "${1:-}" = --erase ]; then
    shift
    out="$out-erase"
    reference=--reference-screen
    measure=--erase
elif [ "${1:-}" = --screen ]; then
    shift
    out="$out-screen"
    reference=--reference-screen
    measure=--screen
elif [ "${1:-}" = --grid ]; then
    shift
    out="$out-grid"
    reference=--reference-grid
    measure=--grid
fi
scratch=.build/dev-optimized
target="$(uname -m)-apple-macosx15.4"
mkdir -p "$out"
if [ "${1:-}" != --skip-build ]; then
    archive="$(scripts/phantom-rust)"
    overlay="$(python3 -B scripts/phantom-terminal.py "$scratch")"
    baseline="$(python3 -B scripts/phantom-terminal.py "$scratch" "$reference")"
    list="$(find "$scratch/out" -path "*/$(uname -m)/SwiftTerm.SwiftFileList" -print -quit)"
    test -s "$list" || { echo 'Build Phantom first.' >&2; exit 1; }
    for mode in before after; do
        dir="$out/$mode"
        mkdir -p "$dir"
        config="$overlay"
        if [ "$mode" = before ]; then config="$baseline"; fi
        xcrun swiftc -swift-version 6 -O -whole-module-optimization -target "$target" \
            ${testing[@]+"${testing[@]}"} \
            -module-name SwiftTerm -parse-as-library -I Rust/PhantomTabs/include \
            -vfsoverlay "$config" -emit-module -emit-module-path "$dir/SwiftTerm.swiftmodule" \
            -emit-object @"$list" -o "$dir/SwiftTerm.o"
        symbols="$(nm -u "$dir/SwiftTerm.o" | awk '/^_phantom_/ { print $1 }' | sort)"
        expected="_phantom_parser_new _phantom_parser_free _phantom_parser_next _phantom_parser_finish _phantom_sgr _phantom_motion _phantom_wrap_back _phantom_tab_stop _phantom_ring _phantom_status"
        # The parser supplies the ASCII prefix. Whole-module optimization
        # can eliminate the separate scanner used by direct print callers.
        if grep -Fxq _phantom_scan <<< "$symbols"; then
            expected="$expected _phantom_scan"
        fi
        if [ "$mode" = after ] || [ "$reference" != --reference-store ]; then
            expected="$expected _phantom_reports_clear _phantom_reports_free _phantom_reports_new _phantom_reports_replace"
        fi
        if [ "$mode" = after ] || [ "$reference" != --reference-grid ]; then
            expected="$expected _phantom_unicode _phantom_glyphs _phantom_ascii_cells _phantom_put_cells _phantom_text_end _phantom_reflow"
            expected="$expected _phantom_arena_new _phantom_arena_snapshot _phantom_arena_free _phantom_arena_sync _phantom_arena_covers"
            expected="$expected _phantom_arena_style _phantom_style_runs _phantom_styled_row _phantom_arena_intern _phantom_arena_count _phantom_arena_cluster"
            expected="$expected _phantom_cells_new _phantom_cells_free _phantom_cells_fill _phantom_cells_copy _phantom_cells_any _phantom_cells_seam _phantom_cells_shift"
        fi
        if [ "$mode" = after ] || { [ "$reference" != --reference-grid ] && [ "$reference" != --reference-paint ]; }; then
            expected="$expected _phantom_paint_spans _phantom_cell_ordinals _phantom_snapshot_scroll _phantom_row_utf8"
        fi
        if [ "$mode" = after ] || { [ "$reference" != --reference-grid ] && [ "$reference" != --reference-resize ]; }; then
            expected="$expected _phantom_resize_rows _phantom_reflow_compact _phantom_reflow_insert _phantom_reflow_layout _phantom_reflow_seams"
        fi
        if [ "$mode" = after ] || { [ "$reference" != --reference-grid ] && [ "$reference" != --reference-screen ]; }; then
            expected="$expected _phantom_advance_line _phantom_line_shift _phantom_rotate_lines _phantom_shift_columns"
            expected="$expected _phantom_erase_line _phantom_erase_plan _phantom_erase_rows _phantom_rectangle _phantom_rectangle_copy _phantom_rectangle_clear"
            if [ "$mode" = after ] || [ "$reference" != --reference-scroll ]; then
                expected="$expected _phantom_scroll _phantom_scroll_feed _phantom_mark_payloads"
            fi
        fi
        if [ "$symbols" != "$(printf '%s\n' $expected | sort)" ]; then
            echo "Unexpected SwiftTerm imports for $mode: $symbols" >&2
            exit 1
        fi
        xcrun swiftc -O -target "$target" -I "$dir" -I Rust/PhantomTabs/include \
            "$dir/SwiftTerm.o" "$archive" evals/phantom/terminal-buffer.swift -o "$dir/test"
        "$dir/test" > "$dir/replay.txt"
        if [ "$measure" = --paint ]; then
            xcrun swiftc -parse-as-library -O -target "$target" -I "$dir" -I Rust/PhantomTabs/include \
                "$dir/SwiftTerm.o" "$archive" evals/phantom/terminal-paint.swift -o "$dir/paint"
            "$dir/paint" "--$mode" > "$dir/frames.txt"
        fi
    done
    cmp "$out/before/replay.txt" "$out/after/replay.txt"
    if [ "$measure" = --paint ]; then
        cmp "$out/before/frames.txt" "$out/after/frames.txt"
        echo "Matched $(wc -l < "$out/after/frames.txt" | xargs) frame and text records"
    fi
fi
if [ "${1:-}" = --build-only ]; then exit 0; fi
if [ "$measure" = --paint ]; then
    exec python3 -B evals/phantom/terminal-pairs.py "$out/before/paint" "$out/after/paint" "$measure"
fi
if [ "$measure" != --measure ]; then
    exec python3 -B evals/phantom/terminal-pairs.py "$out/before/test" "$out/after/test" "$measure"
fi
for mode in before after after before; do
    echo "$mode"
    "$out/$mode/test" "$measure"
done
