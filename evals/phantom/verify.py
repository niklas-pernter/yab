"""Check the signed Phantom artifact and exercise engine selection in a disposable profile."""
import argparse
import os
from pathlib import Path
import plistlib
import signal
import subprocess
import time

import workday


def check_bundle(app):
    contents = app / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if (info.get("CFBundleIdentifier"), info.get("YabDataName")) != ("com.niklaspernter.phantom.dev", "Yab Phantom"):
        raise RuntimeError("This is not the separate Phantom bundle")
    for child in ("MacOS/YabCore", "Frameworks/Chromium Embedded Framework.framework"):
        if (contents / child).exists():
            raise RuntimeError(f"Unexpected Chromium payload: {child}")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    symbols = subprocess.check_output(["nm", "-gU", contents / "MacOS/yab"], text=True)
    # Full-row navigation, step and contender helpers now serve the reference
    # tests. Optimized builds use the key walk and idle sweep entry points.
    expected_functions = {"_phantom_" + name for name in
                          ("index", "lookup", "switch", "back", "idle", "relief", "previews",
                           "lifecycle", "inactive", "sleep_width", "landing", "positions", "folder",
                           "repair", "move", "arrange", "close", "nests", "gather", "layout", "foreground", "lead",
                           "watch", "program", "pulls_new", "pulls_free", "pulls_feed", "shell_open", "shell_exists", "shell_stop",
                           "undo_row", "undo_same_tabs", "undo_pick",
                           "pin_order", "pin_match", "pin_pairs", "put_away", "reopen", "refold", "kept_spot",
                           "indicator", "spaces", "transfer", "restore", "groups", "filters", "compile_filters", "filters_free", "progress", "crashes", "overloaded",
                           "script_sites_new", "script_sites_free", "script_sites_lookup",
                           "core_new", "core_free", "core_replace", "core_splits", "core_patch", "core_touch", "core_focus",
                           "core_reorder", "core_counts",
                           "frame_match", "frames_new", "frames_free", "frames_begin", "frames_reply", "frames_store",
                           "frames_move", "frames_loose", "frames_remove", "frames_clear", "frames_near",
                           "frames_touch", "frames_busy", "frames_resident", "frames_reduced", "frames_plan",
                           "frames_queue", "frames_drain", "frames_hidden", "frames_wake",
                           "icon_queue", "icon_queue_free", "icon_offer", "icon_take", "icon_finished", "icon_cutoff",
                           "core_due", "core_child", "core_enqueue", "core_take", "core_complete", "core_cancel",
                           "core_find", "core_recent", "core_back", "core_gather", "core_near",
                           "residency", "pressure", "moves", "gauge", "partition", "scan", "ring",
                           "encode", "bytes_free", "decode", "decoded_free", "reconcile", "word_score", "bookmarks", "poll",
                           "core_splice", "core_place", "core_after_close", "core_left", "core_history", "core_unlisted",
                           "begin", "advance", "pick", "hold", "holds", "departure", "arrival", "source_links", "parser_new", "parser_free", "parser_next", "parser_finish", "status",
                           "sgr", "motion", "wrap_back", "tab_stop",
                           "reports_new", "reports_free", "reports_replace", "reports_clear", "clean_title",
                           "page_name", "page_name_free", "open_pages", "saved_index", "saved_names_free",
                           "saved_batch", "commands", "unicode", "glyphs",
                           "ascii_cells", "put_cells", "text_end", "reflow",
                           "resize_rows", "reflow_compact", "reflow_insert", "reflow_layout", "reflow_seams",
                           "sleep_guard", "sleep_visit", "sleep_reply", "file_tabs", "filing_anchor",
                           "core_pin_grid", "core_pin_target", "pin_place", "pin_copies", "pin_members",
                           "arena_new", "arena_snapshot", "arena_free", "arena_sync", "arena_covers",
                           "arena_style", "style_runs", "styled_row", "arena_intern", "arena_count", "arena_cluster",
                           "cells_new", "cells_free", "cells_fill", "cells_copy", "cells_any", "cells_seam", "cells_shift",
                           "erase_line", "erase_plan", "erase_rows", "redraw", "tail_plan", "tail_write", "output_plan", "output_write",
                           "rectangle", "rectangle_copy", "rectangle_clear",
                           "paging_follow", "paging_release", "paging_speed", "paging_spring", "paging_rules",
                           "paging_parting", "paging_wheel", "workspace_drag",
                           "drag_landing", "drag_shifts", "drag_pins", "drag_scroll", "drag_herd",
                           "agent_cleanup_new", "agent_cleanup_free", "agent_cleanup_scan", "agent_cleanup_reset",
                           "agent_cleanup_acted", "agent_cleanup_reply", "agent_awake",
                           "advance_line", "line_shift", "rotate_lines", "shift_columns",
                           "core_picks", "core_range", "core_bulk", "tidy_answer", "tidy_plan",
                           "split_edit", "split_neighbor", "cleanup_probe", "cleanup_finish", "cleanup_dust",
                           "scroll", "scroll_feed", "mark_payloads",
                           "process_limit", "process_order", "process_groups", "process_memory", "process_budget",
                           "page_pick", "page_frame", "spare_schedule", "spare_renew", "wake_related",
                           "offer_actions", "offer_places", "offer_routes", "offer_order",
                           "delivery_new", "delivery_free", "delivery_emit", "delivery_poll", "delivery_deadline",
                           "delivery_tick", "delivery_slots", "delivery_wake", "delivery_forget",
                           "window_move", "handoff_match", "handoff_landing", "window_arrival", "window_focus",
                           "restore_rows", "restore_path",
                           "skip_parts", "skip_steps", "skip_index", "skip_free", "skip_candidates", "skip_transform",
                           "paint_spans", "cell_ordinals", "snapshot_scroll", "row_utf8",
                           "player_new", "player_free", "player_rules", "player_heard",
                           "player_promote", "player_sources", "player_plan",
                           "stuck_probe", "stuck_front", "stuck_memory", "stuck_window",
                           "core_activity", "display_event", "display_same_title", "watch_directory", "watch_refresh",
                           "link_routes_new", "link_routes_free", "link_routes_best",
                           "media_tick", "media_read", "media_settle",
                           "media_tracks", "media_reset", "tune_page", "tune_native",
                           "query_walk_new", "query_walk_free", "query_walk_match",
                           "page_update", "page_lightness", "page_tone",
                           "shape_new", "shape_free", "shape_check",
                           "saves_new", "saves_free", "saves_offer", "saves_pending",
                           "saves_seal", "saves_count", "saves_take", "saves_finished",
                           "folder_settle", "folder_slots", "switch_walk_new", "switch_walk_free",
                           "switch_walk_open", "switch_walk_drop", "switch_walk_page",
                           "switch_walk_request", "switch_walk_settle", "target_search",
                           "activity_summary", "activity_workers", "activity_lines",
                           "stage_openings_new", "stage_openings_free", "stage_openings_mark",
                           "stage_openings_check", "stage_openings_copy", "stage_openings_restore",
                           "stage_still", "stage_switch", "stage_plan", "stage_refresh",
                           "core_page", "core_parked", "core_shared",
                           "page_ends_new", "page_ends_free", "page_ends_settle",
                           "page_termination", "page_revival", "page_load",
                           "ext_groups_new", "ext_groups_free", "ext_groups_diff",
                           "ext_group_order", "ext_group_moves", "ext_regrouped", "ext_group_place",
                           "strip_widths", "strip_layout", "strip_items", "strip_points", "strip_slot",
                           "checkpoint_routes", "checkpoint_row", "checkpoint_positions",
                           "key_walk", "key_feed", "core_remove_slot", "parked_probe", "parked_free", "idle_sweep",
                           "numbered", "drag_target", "trim_ghosts",
                           "column_layout", "column_parked", "park_space", "space_turn",
                           "space_slots", "session_files", "session_name", "profile_owners",
                           "follow_kept", "keep_own_today", "kept_marks",
                           "space_neighbor", "workspace_drop", "page_route",
                           "ext_new", "ext_free", "ext_release", "ext_place", "ext_close", "ext_home", "ext_tabs",
                           "ext_row", "ext_activate", "ext_changed", "ext_drain", "downloads_new", "downloads_free",
                           "downloads_start", "downloads_stop", "downloads_offer", "downloads_drain",
                           "dock_new", "dock_free", "dock_report")}
    missing = expected_functions - {line.split()[-1] for line in symbols.splitlines() if line.strip()}
    if missing:
        raise RuntimeError(f"Rust tab functions missing from the app: {sorted(missing)}")
    for signed in (app, contents / "MacOS/YabUpdater", contents / "MacOS/phantom-terminal"):
        signature = subprocess.run(["codesign", "-dvv", signed], capture_output=True, check=True, text=True).stderr
        if not any("flags=" in line and "runtime" in line for line in signature.splitlines()):
            raise RuntimeError(f"Hardened Runtime missing: {signed.name}")
        raw = subprocess.run(["codesign", "-d", "--entitlements", "-", "--xml", signed],
                             capture_output=True, check=True).stdout
        entitlements = plistlib.loads(raw) if raw.strip() else {}
        if signed == app:
            expected = plistlib.loads((Path(__file__).resolve().parents[2] / "yab.entitlements").read_bytes())
            if entitlements != expected:
                raise RuntimeError("App entitlements differ from yab.entitlements")
        elif entitlements:
            raise RuntimeError(f"{signed.name} inherited app permissions")
    print("Verified Rust tab functions, bundle identity, signature, runtime, entitlements and WebKit-only packaging")


def check_cleanup(port):
    """Keep the initial tab open while disposable background tabs come and go."""
    ask = workday.ask
    baseline = ask({"do": "processes"})
    ids = []
    for i in range(24):
        tab = ask({"do": "usage-open", "url": f"http://127.0.0.1:{port}/heavy/{i + 2}", "foreground": False})
        ids.append(tab["id"])
    if workday.load["settled"](20)["loading"]:
        raise RuntimeError("Background tabs did not finish loading")
    for tab in ids:
        if not ask({"do": "eval", "id": tab, "js": "window.heap?.length === 200000"})["value"]:
            raise RuntimeError("Missing page workload")
        if ask({"do": "usage-close", "id": tab})["closed"] != 1:
            raise RuntimeError("Background tab did not close")
    time.sleep(6.5)
    result = ask({"do": "processes"})
    alive = [item for item in result["followed"] if "alive_for" in item]
    print("Closed", len(ids), "tabs, tracked", len(result["followed"]),
          "objects, still alive", len(alive), "delayed releases", len(result["lingering"]))
    if alive or result["built"] != baseline["built"] or len(result["followed"]) < len(ids):
        raise RuntimeError("Unexpected retained pages after close")


def check_choice(app, stored):
    workday.configure_probe()
    if stored:
        subprocess.run(["defaults", "write", workday.load["SUITE"], "YabPageEngine", "-string", "chromium"], check=True)
    pid = workday.start_app(app, "/usr/bin/false", False, None, test_engine_override=not stored)
    try:
        state = workday.ask({"do": "chromium-drm", "op": "default-engine"})
        if state["available"] or state["requested"] != "webKit":
            raise RuntimeError("An override changed the Phantom engine")
        port = workday.load["serve"]()
        tab = workday.ask({"do": "usage-open", "url": f"http://127.0.0.1:{port}/heavy/1"})
        workday.load["settled"](10)
        page = workday.ask({"do": "page-engine", "id": tab["id"]})
        if not (page["engine"] == page["builtEngine"] == "webKit" and not page["loading"]):
            raise RuntimeError("The selected and running engines must both be WebKit")
        if not workday.ask({"do": "eval", "id": tab["id"], "js": "window.heap?.length === 200000"})["value"]:
            raise RuntimeError("The engine did not run the local page")
        print("Verified WebKit with", "a stored preference" if stored else "an environment override")
        if stored:
            check_cleanup(port)
    finally:
        if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    app = parser.parse_args().app.resolve(strict=True)
    check_bundle(app)
    for stored in (False, True):
        check_choice(app, stored)
