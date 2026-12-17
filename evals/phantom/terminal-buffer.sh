#!/bin/bash
# Run after regular Swift tests and an optimized Phantom build.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=build/phantom-scheduling/terminal-buffer
mkdir -p "$out"
for mode in regular phantom; do
    modules=.build/out/Products/Debug
    flags=()
    if [ "$mode" = phantom ]; then
        modules=.build/dev-optimized/out/Products/Debug
        flags+=(-I Rust/PhantomTabs/include "$(scripts/phantom-rust)")
    fi
    references="$(nm -u "$modules/SwiftTerm.o" | awk '/^_phantom_/ {print $1}')"
    if [ "$mode" = phantom ]; then
        for symbol in _phantom_scan _phantom_ring _phantom_parser_new _phantom_parser_free _phantom_parser_next _phantom_parser_finish \
            _phantom_sgr _phantom_motion _phantom_wrap_back _phantom_tab_stop \
            _phantom_status _phantom_reports_replace _phantom_reports_clear _phantom_reports_new _phantom_reports_free \
            _phantom_redraw _phantom_output_plan _phantom_output_write _phantom_tail_plan _phantom_tail_write _phantom_same_row \
            _phantom_unicode _phantom_glyphs _phantom_ascii_cells _phantom_put_cells _phantom_text_end _phantom_reflow \
            _phantom_resize_rows _phantom_reflow_compact _phantom_reflow_insert _phantom_reflow_layout _phantom_reflow_seams \
            _phantom_paint_spans _phantom_cell_ordinals _phantom_snapshot_scroll _phantom_row_utf8 \
            _phantom_arena_new _phantom_arena_snapshot _phantom_arena_free _phantom_arena_sync _phantom_arena_covers \
            _phantom_arena_style _phantom_style_runs _phantom_styled_row _phantom_arena_intern _phantom_arena_count _phantom_arena_cluster \
            _phantom_cells_new _phantom_cells_free _phantom_cells_fill _phantom_cells_copy _phantom_cells_any _phantom_cells_seam _phantom_cells_shift \
            _phantom_scroll _phantom_scroll_feed _phantom_mark_payloads _phantom_advance_line _phantom_line_shift _phantom_rotate_lines _phantom_shift_columns \
            _phantom_erase_line _phantom_erase_plan _phantom_erase_rows _phantom_rectangle _phantom_rectangle_copy _phantom_rectangle_clear; do
            grep -Fx "$symbol" <<< "$references" >/dev/null
        done
    elif [ -n "$references" ]; then
        echo "Regular SwiftTerm unexpectedly links to Phantom" >&2
        exit 1
    fi
    xcrun swiftc -O -target "$(uname -m)-apple-macosx15.4" -I "$modules" "$modules/SwiftTerm.o" \
        ${flags[@]+"${flags[@]}"} evals/phantom/terminal-buffer.swift -o "$out/$mode"
    "$out/$mode" > "$out/$mode.txt"
done
cmp "$out/regular.txt" "$out/phantom.txt"
grep -E '^[a-z]+ [0-9]+$' "$out/phantom.txt"
