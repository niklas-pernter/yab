#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Swift lends inputs synchronously. The window core, encoded bytes,
// terminal status index, compiled filters and decoded session each have an explicit release call.
// Slots refer to positions before sorting. No tab or page pointers cross.
typedef struct { uint8_t bytes[16]; } PhantomID;
typedef struct { PhantomID first, second; } PhantomPair;

// Two caller-owned descriptors on success. Output is the stream read by
// the parser. The master is for input, size, tty settings and job control.
typedef struct { int32_t pid, master, output; size_t replay; } PhantomShell;
PhantomShell phantom_shell_open(const char *key, const char *helper, const char *shell, const char *home,
                                const uint8_t *env, size_t length, uint16_t rows, uint16_t cols);
bool phantom_shell_exists(const char *key);
void phantom_shell_stop(const char *key);
typedef struct {
    PhantomID id;
    double touched;
    size_t slot;
    bool active, agent, retained, asleep;
} PhantomTab;

size_t phantom_switch(PhantomTab *tabs, size_t count, const PhantomPair *pairs, size_t npairs, size_t limit);
// Caller excludes the closing tab and sealed tabs. Returns count if none.
size_t phantom_back(const PhantomTab *tabs, size_t count, bool live_only);

typedef struct {
    double idle;
    uint64_t bytes;
    size_t slot;
    size_t recent;  // 0 if outside the protected set, 1 for most recent
    bool revisited, last_resort;
} PhantomSleeper;

// A synchronous sweep only. Status 0 unprobed, 1 eligible, 2 last resort,
// 3 protected. Live activity is never cached between sweeps.
typedef struct {
    PhantomID id;
    double idle;
    uint8_t status;
    bool revisited, bench, pin, kept, placed, shell, refused, chromium;
} PhantomSweepPage;
typedef struct { size_t count, local; bool probe; } PhantomSweepPlan;
// Mode 0 idle in source order, 1 idle by engine, 2 critical pressure.
// Output holds count entries. When probe is true, check those slots and
// repeat. Otherwise the first local slots precede the Chromium queue.
PhantomSweepPlan phantom_idle_sweep(const PhantomSweepPage *, size_t count, const PhantomID *recent,
                                    size_t nrecent, uint8_t mode, PhantomSleeper *out);


size_t phantom_idle(PhantomSleeper *tabs, size_t count, double wait);
size_t phantom_relief(const PhantomSleeper *eligible, size_t count);

// Ranks process loads only. The host checks the site of every live view,
// the target store and media exclusions before relating WebKit views.
size_t phantom_process_limit(uint64_t memory);
typedef struct { uint64_t page, worker; } PhantomProcessBudget;
PhantomProcessBudget phantom_process_budget(uint64_t memory, double heavy_mb, double roomy_mb,
                                            double worker_mb, intptr_t pressure);
// Probe events 0 begin, 1 answered, 2 timeout. Responses are ignored,
// started, answered, retry, judge or canceled. Only a matching token settles.
typedef struct { PhantomID token; size_t strikes; bool asking; } PhantomStuckProbe;
uint8_t phantom_stuck_probe(PhantomStuckProbe *, const PhantomID *, uint8_t event, bool current,
                            double elapsed, double patience, size_t limit);
typedef struct { bool dev, visible, page, dialog, process, gpu, reuse; } PhantomStuckWindow;
// 0 reuse baseline, 1..6 native skip reasons, 7 sample a new baseline.
uint8_t phantom_stuck_window(PhantomStuckWindow);
typedef struct { double page, gpu; uint8_t action; } PhantomStuckFront;
// 0 invalid, 1 page spinning, 2 GPU busy, 3 cooling down, 4 check live media.
PhantomStuckFront phantom_stuck_front(double span, double page_cpu, double gpu_cpu,
                                      double waiting, double since_end, double rest);
// 0 keep, 1 check ordinary siblings, 2 read reload history, 3 check workers,
// 4 check workers with loading waived, 5 sleep, 6 reload, 7 stop.
uint8_t phantom_stuck_memory(uint64_t bytes, uint64_t limit, bool worker, bool history,
                             double since_reload, bool checked, bool safe);
size_t phantom_process_order(const size_t *loads, size_t count, size_t limit, size_t *order);
typedef struct { size_t slot; int32_t pid; bool worker; } PhantomProcessPage;
typedef struct { size_t start, count; int32_t pid; bool worker; } PhantomProcessGroup;
// Groups and slots each have room for count entries. Slots retain page order
// within a PID, including non-worker siblings in a worker's process.
size_t phantom_process_groups(const PhantomProcessPage *pages, size_t count, bool workers_only,
                              PhantomProcessGroup *groups, size_t *slots);
typedef struct {
    uint64_t bytes, share;
    size_t views;
    bool measured, known;
} PhantomProcessMemory;
typedef struct { uint64_t bytes; size_t views; bool complete; } PhantomProcessTotals;
PhantomProcessTotals phantom_process_memory(PhantomProcessMemory *samples, size_t count);

// The host supplies fresh observations for each decision. No page
// references or response callbacks cross this boundary.
typedef struct {
    double since_audio, audio_grace;
    bool front, split, blank, asleep, terminal, page, loading;
    bool audio, floating, pip, document, chromium;
    bool bench, worker, agent_reload, pin, kept, folder_placed, sweep;
    bool skip_front, skip_loading, skip_bench, skip_pin, skip_kept, skip_site, skip_notices;
    bool captured, camera, microphone, screen, downloading, answering, opener;
    bool children_checked, waiting, activity_checked, unavailable;
    bool site_checked, site, notices_checked, notices;
} PhantomSleepActivity;
// Zero permits sleep, 1..24 are reasons, 25..29 request a live check.
uint8_t phantom_sleep_guard(const PhantomSleepActivity *);
typedef struct {
    bool moved, gone, same_page, same_document, idle, stopped, enabled, revisited;
    bool manual, requested_front, same_visit;
} PhantomSleepVisit;
// 0 unchanged, 1 page changed, 2 waive on-screen, 3 recheck visit.
uint8_t phantom_sleep_visit(PhantomSleepVisit);
// Answer: 0 unknown, 1 clear, 2 unsaved. Result: see PhantomSleepPolicy.Reply.
uint8_t phantom_sleep_reply(uint8_t answer, bool draft, bool urgent, bool deaf);

// Cleanup is separate from sleep. No stage or page handles cross the boundary.
typedef struct {
    double touched, elsewhere;
    bool active, split, peek, retained, bench, blank, unread, terminal, asleep;
} PhantomCleanupTab;
// 0 keep, 1 check tasks, 2 check tasks and live page activity.
uint8_t phantom_cleanup_probe(PhantomCleanupTab tab, double now, double wait, bool automatic, bool sleeps);
typedef struct { PhantomID id; size_t folder; bool eligible; } PhantomCleanupCandidate;
// Folder 0 means no group. Empty roots are set to zero if any member stays.
void phantom_cleanup_finish(PhantomCleanupCandidate *row, size_t count, bool automatic,
                            size_t *roots, size_t nroots);
typedef struct { PhantomID id, mate; bool shared, first; uint8_t action; } PhantomDustTab;
// 0 leave the shared row, 1 fold one tab, 2 fold the whole split.
void phantom_cleanup_dust(PhantomDustTab *row, size_t count);

typedef struct {
    double used;
    size_t bytes, slot;
    bool reduced, near, showing;
    bool halve, drop;
} PhantomPreview;

void phantom_previews(PhantomPreview *frames, size_t count, size_t budget, size_t whole);

// A single main-actor cache across all stages. No URLs or surfaces cross.
typedef struct PhantomFrames PhantomFrames;
typedef struct {
    double width, height, scale, zoom, magnification, scroll;
    bool dark;
} PhantomViewport;
typedef struct { PhantomID owner; uint64_t token; uint8_t action; } PhantomFrameAction;
enum { PhantomFrameDrop = 1, PhantomFrameReduce, PhantomFrameHold, PhantomFrameLoosen };
enum { PhantomFrameFirm, PhantomFrameFit, PhantomFrameWarning, PhantomFrameCritical };
PhantomFrames *phantom_frames_new(void);
void phantom_frames_free(PhantomFrames *);
uint8_t phantom_frame_match(PhantomViewport drawn, PhantomViewport current, bool same_address, bool loose);
uint64_t phantom_frames_begin(PhantomFrames *, PhantomID, double now, double reuse, bool matches);
bool phantom_frames_reply(PhantomFrames *, PhantomID, uint64_t request, bool finish);
uint64_t phantom_frames_store(PhantomFrames *, PhantomID, size_t bytes, double drawn, bool reduced);
bool phantom_frames_move(PhantomFrames *, uint64_t token, PhantomID destination, double now, bool loose);
bool phantom_frames_loose(const PhantomFrames *, uint64_t token);
void phantom_frames_remove(PhantomFrames *, PhantomID, bool cancel);
void phantom_frames_clear(PhantomFrames *);
void phantom_frames_near(PhantomFrames *, const PhantomID *, size_t count);
void phantom_frames_touch(PhantomFrames *, uint64_t token);
void phantom_frames_busy(PhantomFrames *, uint64_t token, bool showing, bool reading);
// Queue a window's near-set refresh. Window 0 asks only for a fit after
// thumbnail reads. Drain returns unique keys newest first, 0 last if used.
bool phantom_frames_queue(PhantomFrames *, uintptr_t window);
size_t phantom_frames_drain(PhantomFrames *, uintptr_t *windows, size_t capacity);
// When the final stage detaches, schedule at most one cache-wide wake.
typedef struct { double wait; bool firm; } PhantomFrameWake;
double phantom_frames_hidden(PhantomFrames *, uint64_t token, bool reading, double now);
PhantomFrameWake phantom_frames_wake(PhantomFrames *, double now);
void phantom_frames_resident(PhantomFrames *, uint64_t token, bool held);
bool phantom_frames_reduced(PhantomFrames *, uint64_t token, size_t bytes);
// At most one change per owner. SIZE_MAX indicates insufficient capacity.
size_t phantom_frames_plan(PhantomFrames *, uint8_t mode, size_t budget, size_t whole, size_t kept,
                           PhantomFrameAction *, size_t capacity);

// Only sanitized site keys enter this queue. Finish every reserved slot,
// including skipped requests. A negative result means no slot was issued.
typedef struct PhantomIconQueue PhantomIconQueue;
PhantomIconQueue *phantom_icon_queue(size_t limit);
void phantom_icon_queue_free(PhantomIconQueue *);
intptr_t phantom_icon_offer(PhantomIconQueue *, const uint8_t *site, size_t bytes);
intptr_t phantom_icon_take(PhantomIconQueue *);
void phantom_icon_finished(PhantomIconQueue *);
uint64_t phantom_icon_cutoff(uint64_t *uses, size_t count, size_t limit);

typedef struct { PhantomID id; size_t slot; } PhantomLocation;
void phantom_index(PhantomLocation *row, size_t count);
size_t phantom_lookup(const PhantomLocation *row, size_t count, const PhantomID *id);
size_t phantom_step(const bool *skip, size_t count, size_t from, intptr_t direction);

// The inputs describe one browser row, in display order. Never send URLs,
// page contents, or WebKit handles. Rust writes only the two output fields.
typedef struct {
    bool visible, recent, sleeping, pictured;
    uint8_t tier;  // 0 hot, 1 warm, 2 cold, 3 dormant
    bool nearby;
} PhantomActivity;
void phantom_lifecycle(PhantomActivity *row, size_t count);
size_t phantom_sleep_width(bool saving, int32_t pressure);
uint8_t phantom_inactive(bool slow, bool saving);

// Signed positions allow the host to distinguish an absent tab from slot 0.
typedef struct { PhantomID id, parent; bool linked; } PhantomLink;
size_t phantom_landing(const PhantomLink *row, size_t count, size_t source, size_t top, bool paired);
void phantom_positions(const PhantomID *row, size_t count, const PhantomID *keys, size_t nkeys, intptr_t *slots);

// Visitors are in display order. The current row comes first, then each
// home once. Pass parked rows only for a full save. Pins have their own file.
typedef struct { PhantomID home; size_t slot; } PhantomCheckpointVisit;
typedef struct { PhantomID space; size_t start, count; } PhantomCheckpointRow;
// Lend count slots and 1 + visits + parked rows. Zero means invalid input.
size_t phantom_checkpoint_routes(PhantomID current, PhantomID pins, size_t count,
                                 const PhantomCheckpointVisit *, size_t visits,
                                 const PhantomID *, size_t parked, size_t *slots, PhantomCheckpointRow *rows);
typedef struct {
    bool pinned, kept, everywhere, has_key, listed, mail_agent;
    bool include, clear_key, new_key, mirror;
} PhantomCheckpointTab;
// Returns whether this space includes any shared pins.
bool phantom_checkpoint_row(PhantomCheckpointTab *, size_t count, bool shared, bool mirrors);
typedef struct { size_t slot, first, second; } PhantomCheckpointPair;
typedef struct { size_t pairs; intptr_t front; } PhantomCheckpointPositions;
PhantomCheckpointPositions phantom_checkpoint_positions(const PhantomID *, size_t count,
    const PhantomPair *, size_t pairs, PhantomID active, bool selected, PhantomCheckpointPair *out);
// Folder keys are dense and one-based. Zero denotes no folder. Path
// validation clears discarded steps without shifting the source indices.
void phantom_restore_path(size_t *path, size_t count, size_t own, size_t depth);
typedef struct {
    size_t folder, start, count;
    bool valid, mail, pin, kept, today, ordinary, search, linked, live;
    bool include, keyed, shared;
} PhantomRestoreTab;
// source indexes either steps or entries. marks and live index entries.
// All three are one-based with zero for absent.
typedef struct {
    size_t source, parent, marks, live;
    bool step, search, linked, ordinary, fleeting;
} PhantomRestoreFolder;
typedef struct {
    size_t keyed, depth;
    intptr_t active;
    bool selected, fresh, mail, shared;
} PhantomRestoreOptions;
typedef struct { intptr_t active, shared; bool fresh; } PhantomRestoreSelection;
PhantomRestoreSelection phantom_restore_rows(PhantomRestoreTab *tabs, size_t count, size_t *path, size_t steps,
    PhantomRestoreFolder *folders, size_t keys, PhantomRestoreOptions options);
typedef struct { size_t order, more; bool kept, shown, listed; } PhantomMember;
size_t phantom_folder(PhantomMember *row, size_t count, size_t limit, bool open, bool sealed, bool carried, bool folding);
typedef struct { PhantomPair pair; double share; size_t slot; } PhantomSplit;
size_t phantom_restore(PhantomSplit *pairs, size_t count, double least, double most);

// An arrangement undo borrows live tabs followed by replacement tabs.
// Marks get a matching source slot or count. The output holds count slots.
typedef struct { PhantomID id; bool pin, kept; size_t source; } PhantomUndoTab;
typedef struct { PhantomPair pair; bool keep; } PhantomUndoPair;
size_t phantom_undo_row(const PhantomUndoTab *sources, size_t count, const PhantomID *replaced,
                        size_t replacements, PhantomUndoTab *marks, size_t nmarks,
                        PhantomUndoPair *pairs, size_t npairs, size_t *order);
bool phantom_undo_same_tabs(const PhantomID *before, size_t n, const PhantomID *after, size_t m);
// end is the cumulative number of closed IDs through this step.
typedef struct { size_t end; double deadline; bool closed, expires; } PhantomUndoStep;
typedef struct { size_t step, ghost; } PhantomUndoChoice;
PhantomUndoChoice phantom_undo_pick(const PhantomUndoStep *steps, size_t nsteps, const PhantomID *ids,
                                    size_t nids, const PhantomID *ghosts, size_t nghosts, double now, bool checking);

typedef struct { size_t start, length, first; bool eligible; } PhantomKey;
void phantom_groups(const uint8_t *bytes, size_t size, PhantomKey *keys, size_t count);
typedef struct { size_t start, length; bool badfilter, skip; } PhantomLine;
size_t phantom_filters(const uint8_t *bytes, size_t size, PhantomLine *lines, size_t capacity, size_t *cursor);

typedef struct { double last; int64_t received, total; bool started; } PhantomMeter;
bool phantom_progress(PhantomMeter *meter, double now, double interval, int64_t received, int64_t total);
size_t phantom_crashes(double *times, size_t count, double now, double window, size_t limit);
typedef struct { double time, cpu; } PhantomSample;
bool phantom_overloaded(const PhantomSample *samples, size_t count, double window, double share, size_t *discard);

// Row mutations return permutations over the original snapshot.
typedef struct { size_t slot; bool reversed; } PhantomRepair;
typedef struct { size_t kept; bool changed, valid; } PhantomRowResult;
PhantomRowResult phantom_repair(const PhantomID *row, size_t count, const PhantomPair *pairs, size_t npairs,
                                PhantomRepair *kept, size_t *order);
bool phantom_move(const PhantomID *row, size_t count, PhantomPair drag, size_t target, size_t *order);
// Operation 0 creates, 1 replaces, 2 swaps. A missing slot equals count.
// Output has count + 2 slots. New anchor and moving copies use count, count + 1.
typedef struct {
    size_t anchor, moving, displaced, kept;
    uint8_t operation;
    bool leading, anchor_filed, moving_filed;
} PhantomSplitEdit;
typedef struct { size_t count; bool inherit_moving; } PhantomSplitPlan;
PhantomSplitPlan phantom_split_edit(size_t count, PhantomSplitEdit edit, size_t *order);
typedef struct { PhantomID id; double touched; bool pin, bench, agent, blank; } PhantomSplitCandidate;
size_t phantom_split_neighbor(const PhantomSplitCandidate *row, size_t count, size_t active,
                              const PhantomPair *pairs, size_t npairs);
typedef struct { PhantomID id; bool pin; } PhantomRowTab;
bool phantom_arrange(const PhantomRowTab *row, size_t count, const PhantomID *requested, size_t nrequested, size_t *order);
typedef struct { PhantomID id; bool retained, sealed, agent, close, rest; } PhantomCloseTab;
size_t phantom_close(PhantomCloseTab *row, size_t count, const PhantomID *selected, size_t nselected, bool mail);

// Put Away emits the surviving prefix followed by the closing slots in
// reverse display order. Recently Closed keeps all page data in Swift.
typedef struct { PhantomID id; bool picked, visible, retained, terminal; } PhantomArchive;
size_t phantom_put_away(const PhantomArchive *row, size_t count, size_t *order);
typedef struct { PhantomID batch; intptr_t index; bool batched; } PhantomGhost;
// selected holds up to count ghost indices. order has room for live + count
// indices into the existing row followed by the restored tabs in selected order.
size_t phantom_reopen(const PhantomGhost *ghosts, size_t count, PhantomID batch,
                      size_t live, size_t kept, size_t *selected, size_t *order);
// end indexes the end of this tab's ancestor flags. Either output may be
// NULL. Non-NULL buffers have count slots. Returns the visible slot count.
typedef struct { size_t end; bool sealed, bare, shown, open; } PhantomNavigationTab;
size_t phantom_navigation(const PhantomNavigationTab *row, size_t count, const bool *paths,
                          size_t npaths, bool *skip, size_t *slots);
// Feed the requested range in ascending order until length is zero.
// Each range has local ancestor offsets. Keep the same output between calls.
typedef struct {
    size_t total, start, length, remaining, target, filled;
    bool reverse;
} PhantomKeyWalk;
PhantomKeyWalk phantom_key_walk(size_t count, size_t from, intptr_t direction, size_t limit);
void phantom_key_feed(PhantomKeyWalk *, const PhantomNavigationTab *row, size_t count,
                      const bool *paths, size_t npaths, size_t *out, size_t capacity);
// Both destinations return count if there is no target. No mate uses count.
size_t phantom_numbered(intptr_t index, const size_t *slots, size_t nslots, size_t count);
size_t phantom_drag_target(size_t count, size_t pinned, size_t from, size_t mate,
                           bool pin, bool nudge, intptr_t requested);
typedef struct { PhantomID id, batch; bool batched, added; } PhantomClosedTab;
typedef struct { PhantomID id; bool empty, keep; } PhantomTidyBatch;
// Only the suffix starting at the returned offset has valid added flags.
size_t phantom_trim_ghosts(PhantomClosedTab *list, size_t count, const PhantomID *previous,
                          size_t nprevious, PhantomTidyBatch *tidy, size_t ntidy);

typedef struct { size_t folder; intptr_t position; bool alone, kept, attach; } PhantomRefile;
size_t phantom_refold(PhantomRefile *back, size_t count, const size_t *existing, size_t live, size_t *kept);
size_t phantom_kept_spot(const size_t *overlap, size_t count, intptr_t requested);

// Filing uses the current row's slots only. A pick is one-based in the
// caller's selection. Zero means unpicked. A missing partner uses count.
typedef struct {
    size_t pick, mate;
    bool pin, kept, keepable, bench, within, under_root, head;
} PhantomFilingTab;
typedef struct { uint8_t kind; bool indexed; intptr_t index, anchor; } PhantomFilingRequest;
typedef struct { size_t start, count; } PhantomFilingPlan;
typedef struct { size_t first; intptr_t before; } PhantomFilingAnchor;
PhantomFilingAnchor phantom_filing_anchor(const PhantomFilingTab *row, size_t count, intptr_t around);
// Nonempty plans write a permutation of count slots. The moved run starts
// at start and has count elements in that permutation.
PhantomFilingPlan phantom_file_tabs(const PhantomFilingTab *row, size_t count,
                                    PhantomFilingRequest request, size_t *order);

// start and length select the root-to-leaf path in the shared paths buffer.
typedef struct { PhantomID id; size_t start, length; bool pin, shared, kept, visiting; } PhantomTreeTab;
typedef struct { size_t folder, start, length; } PhantomRun;
size_t phantom_nests(const PhantomTreeTab *tabs, size_t count, const size_t *paths, size_t npaths,
                     PhantomRun *runs, size_t nfolders, size_t *members, size_t capacity);
bool phantom_gather(const PhantomTreeTab *tabs, size_t count, const size_t *paths, size_t npaths,
                    const PhantomID *tasks, size_t ntasks, size_t *order);
typedef struct { size_t depth, count, visible; bool open, folding, carried, head; } PhantomBranch;
typedef struct { PhantomID id; size_t order; bool asking, awake, focused, suppressed, owner, shown, listed; } PhantomLeaf;
size_t phantom_layout(PhantomBranch *branches, size_t nbranches, const size_t *paths, size_t npaths,
                      PhantomLeaf *leaves, size_t nleaves);

// The window lends a single sidebar snapshot. Spans address the host's
// folder lists. All output indices refer to this same snapshot.
typedef struct { size_t start, count; } PhantomColumnSpan;
typedef struct {
    PhantomID id;
    PhantomColumnSpan heads, ahead, today;
    bool pin, kept, shown, listed, more, hide_more, folded, out, dust, pinning, skip, target, held;
} PhantomColumnTab;
typedef struct { bool present, hidden; } PhantomColumnHead;
typedef struct { PhantomColumnSpan members, empty; size_t depth; } PhantomColumnTrail;
typedef struct {
    PhantomColumnSpan block, today;
    double row, line, gap;
    intptr_t insertion;
    bool lined, force_line, cells;
} PhantomColumnShape;
// Kinds are tab, empty, line, gap, new tab, folder, more, formation, child.
typedef struct { size_t slot, mate; double y, height; uint8_t kind; } PhantomColumnRow;
size_t phantom_column_layout(const PhantomColumnTab *, size_t count, const PhantomPair *, size_t pairs,
                             const PhantomColumnHead *, size_t heads, const PhantomColumnTrail *, size_t trails,
                             const PhantomID *, size_t members, PhantomColumnShape, PhantomColumnRow *, size_t capacity);
typedef struct { size_t pair, mate; bool second, tucked; } PhantomColumnSide;
void phantom_column_parked(const PhantomRowTab *, size_t count, size_t original, const PhantomPair *, size_t pairs,
                           PhantomColumnSide *);

// Drag snapshots last one synchronous planning or drawing pass. Paths
// contain local folder indices, with SIZE_MAX reserved for no folder.
typedef struct {
    size_t start, length, run, standing;
    bool kept, shown, more, second, bare, trail;
} PhantomDragRow;
typedef struct { size_t index, depth, start, length; bool kept, same, nested; } PhantomDragOption;
typedef struct { size_t from, line_rows; double want; intptr_t deep; } PhantomDragRequest;
typedef struct { size_t choice, slot; } PhantomDragLanding;
PhantomDragLanding phantom_drag_landing(const PhantomDragRow *, size_t count, const PhantomDragOption *, size_t options,
                                        const size_t *paths, size_t length, const size_t *tails, size_t folders, PhantomDragRequest);
typedef struct { intptr_t from, to; double delta; } PhantomDragShift;
void phantom_drag_shifts(PhantomDragShift *, size_t count, intptr_t was_line, intptr_t will_line, double step, double shorter);
typedef struct { double x, y; } PhantomDragDelta;
void phantom_drag_pins(PhantomDragDelta *, size_t count, size_t from, size_t to, size_t columns,
                       double width, double height, double gap, double top);
double phantom_drag_scroll(double y, double top, double bottom);
typedef struct { size_t rows, targets; bool line; } PhantomDragCell;
typedef struct { size_t offset; bool staying; } PhantomDragTarget;
typedef struct { size_t index, target; } PhantomDragHerd;
PhantomDragHerd phantom_drag_herd(const PhantomDragCell *, size_t count, const PhantomDragTarget *, size_t targets,
                                 intptr_t gap, double y, double step, double line_step);

// Horizontal tab strip. Folder paths contain indices into the borrowed
// folder buffer. Entry zero is the divider between kept and ordinary tabs.
typedef struct { double outer, inner, active_inner, active_outer, content; } PhantomStripWidths;
PhantomStripWidths phantom_strip_widths(double room, size_t outer, size_t inner, double fixed,
                                      bool active_inside, bool active_outside, double full, double titled, double minimum);
typedef struct {
    size_t start, length;
    double x;
    bool pin, kept, shown, more, active, away, held, grouped;
} PhantomStripTab;
typedef struct { double width, x; bool placed; } PhantomStripFolder;
typedef struct { size_t slot; double width; } PhantomStripEmpty;
typedef struct {
    PhantomStripWidths widths;
    double gap, pin, more;
    size_t start, length;
    bool planned, pinned, kept, out;
} PhantomStripPlan;
bool phantom_strip_layout(PhantomStripTab *, size_t count, PhantomStripFolder *, size_t folders,
                          const size_t *paths, size_t length, const PhantomStripEmpty *, size_t empty, PhantomStripPlan);
// Arriving rows use start and length to index the already ordered heads.
// Item kinds 0..3 are tab, folder head, more and divider. SIZE_MAX on failure.
typedef struct { size_t slot; uint8_t kind; } PhantomStripItem;
size_t phantom_strip_items(const PhantomStripTab *, size_t count, size_t heads, PhantomStripItem *, size_t capacity);
typedef struct { intptr_t key; double value; bool folder; } PhantomStripPoint;
size_t phantom_strip_points(PhantomStripPoint *, size_t count);
double phantom_strip_slot(const PhantomStripPoint *, size_t count, double leading, double stride);

// Tidy lends only positions and current row flags. Runs begin as ranges
// into numbers. Their folder field indexes the original list of names.
// Validated runs refer to the compacted numbers, or to order after planning.
typedef struct { bool pin, kept, eligible; } PhantomTidyTab;
size_t phantom_tidy_answer(PhantomRun *runs, size_t ngroups, intptr_t *numbers, size_t nnumbers,
                           intptr_t count, intptr_t origin);
size_t phantom_tidy_plan(const PhantomTidyTab *row, size_t count, const intptr_t *slots, size_t nslots,
                         PhantomRun *runs, size_t ngroups, const intptr_t *numbers, size_t nnumbers,
                         size_t *order);

typedef struct { int32_t group; bool command, directory; } PhantomForeground;
PhantomForeground phantom_foreground(int32_t previous, int32_t shell, int32_t group);
// Zero-initialize one watch per terminal. The callback reads the live PTY group.
typedef struct { double sampled, directory_sampled; int32_t shell, group; bool retry; } PhantomWatch;
typedef int32_t (*PhantomGetGroup)(int32_t);
// Source: 0 event, 1 clock, 2 detached clock, 3 same-job progress, 4 detached with exit notifications.
double phantom_watch_delay(const PhantomWatch *, double now, bool parked, bool observing_exit);
PhantomForeground phantom_watch(PhantomWatch *, int32_t shell, int32_t fd, double now,
                                 uint8_t source, bool unresolved, PhantomGetGroup);
// Command bytes replace the start of a KERN_PROCARGS2 response. Agents are
// 0 unknown, 1 Claude Code, 2 Codex, 3 Gemini.
typedef struct { size_t length; uint8_t agent; } PhantomProgram;
PhantomProgram phantom_program(uint8_t *bytes, size_t count);
typedef struct PhantomPulls PhantomPulls;
PhantomPulls *phantom_pulls_new(void);
void phantom_pulls_free(PhantomPulls *);
void phantom_pulls_feed(PhantomPulls *, const uint8_t *, size_t, void *,
                        void (*)(void *, const uint8_t *, size_t));
// States: 0 absent, 1 blocked, 2 working, 3 done, 4 failed, 5 idle.
size_t phantom_lead(const uint8_t *states, size_t count);
// 255 separates rows of terminal status codes.
size_t phantom_workspace_asks(const uint8_t *states, size_t count);
typedef struct { bool unseen; uint8_t state; } PhantomIndicator;
PhantomIndicator phantom_indicator(uint8_t previous, uint8_t current, bool active, bool running, bool unseen);
typedef struct { bool first, terminal, workspace, current; } PhantomSpace;
typedef struct { bool enabled, terminal, mail, pages, skip; size_t mail_at; } PhantomNavigation;
// One extra output slot for Mail, which is represented by count.
size_t phantom_spaces(const PhantomSpace *spaces, size_t count, PhantomNavigation nav, size_t *order);
// Inclusive page indices. A missing Terminal group or Mail page uses count.
typedef struct { size_t first, last; bool hold_word, move_doors; } PhantomPageRoute;
PhantomPageRoute phantom_page_route(size_t count, size_t home, ptrdiff_t from, ptrdiff_t toward,
                                    size_t terminal, size_t mail);

// Column gestures use points and seconds. Step 1 means the following page.
typedef struct {
    double follow, give, still, recent, response, damping, notches, points, gather, quiet, hold;
} PhantomPagingRules;
PhantomPagingRules phantom_paging_rules(void);
typedef struct { double offset, opacity; intptr_t toward; bool build; } PhantomPagingFollow;
PhantomPagingFollow phantom_paging_follow(double travel, double page, bool back, bool forward);
typedef struct { intptr_t step; double target, velocity, pace; } PhantomPagingRelease;
PhantomPagingRelease phantom_paging_release(double offset, double speed, double page, bool back, bool forward);
typedef struct { double time, delta; } PhantomPagingSample;
double phantom_paging_speed(const PhantomPagingSample *, size_t count, double lifted);
typedef struct { double stiffness, friction, velocity, value; } PhantomPagingSpring;
PhantomPagingSpring phantom_paging_spring(double response, double velocity, double time);
// 0 release now, 1 after the swipe, 2 remain held.
uint8_t phantom_paging_parting(bool scroll, bool began, bool ended, bool momentum, double time, double held);
// Zero initialize one wheel per event stream. A null wheel only classifies.
// Across zero leaves the event to the rows. A zero step still takes the event.
typedef struct { double sum, way, last, turned; bool repeating; } PhantomPagingWheel;
typedef struct { double across; intptr_t step; } PhantomWheelResult;
PhantomWheelResult phantom_paging_wheel(PhantomPagingWheel *, double dx, double dy,
                                       bool precise, bool shift, double time);
// Displaced workspace marks occupy [first,end). The dragged mark follows lift.
typedef struct { size_t slot, first, end; double shift; } PhantomWorkspaceDrag;
PhantomWorkspaceDrag phantom_workspace_drag(size_t count, size_t from, double lift, double pitch);

// Saved slot, or count if no destination. For drops current marks the dragged workspace.
size_t phantom_space_neighbor(const PhantomSpace *spaces, size_t count, size_t closing);
size_t phantom_workspace_drop(const PhantomSpace *spaces, size_t count, size_t target);
typedef struct { PhantomID id; bool terminal, shy, traveling, active, moving; } PhantomTransfer;
typedef struct { PhantomPair pair; bool keep, transfer; } PhantomTransferPair;
bool phantom_transfer(PhantomTransfer *row, size_t count, PhantomTransferPair *splits, size_t npairs, bool parked);

// Borrow the page order before animation and the live row after settling pins.
typedef struct { bool forward, visit; } PhantomSpaceTurn;
PhantomSpaceTurn phantom_space_turn(const PhantomID *pages, size_t count, PhantomPair route,
                                    bool carrying, bool returning, bool mail);
// Route flags for tab destinations and split membership: 1 local, 2 aside,
// 4 joining the shared pins, 8 traveling. Home: 0 unchanged, 1 set, 2 clear.
typedef struct {
    PhantomID id;
    bool traveling, bench, shared, active, has_home, returning;
    uint8_t route, home;
} PhantomParkingTab;
typedef struct { PhantomPair pair; uint8_t routes; } PhantomParkingPair;
typedef struct { size_t local; bool remember, park_shared; } PhantomParkingPlan;
PhantomParkingPlan phantom_park_space(PhantomParkingTab *row, size_t count, PhantomParkingPair *splits,
                                      size_t npairs, bool from_shared, bool to_shared);

// A main-actor window owns the opaque core and releases it exactly once.
// Inputs are copied synchronously. No UI or WebKit references enter Rust.
typedef struct PhantomCore PhantomCore;
typedef struct {
    PhantomID id;
    double touched;
    size_t space, slot;
    bool agent, retained, asleep, guest;
    PhantomID parent;
    bool linked, pin, kept, revisited, has_opener, shared, shell;
    PhantomID opener;
    double awake;
    uintptr_t page;
} PhantomRecord;
typedef struct { PhantomID id; size_t space, slot; bool parked; } PhantomHit;
PhantomCore *phantom_core_new(void);
void phantom_core_free(PhantomCore *);
void phantom_core_replace(PhantomCore *, bool parked, const PhantomRecord *, size_t count);
void phantom_core_splits(PhantomCore *, bool parked, const PhantomPair *, size_t count);
bool phantom_core_patch(PhantomCore *, bool parked, size_t offset, PhantomRecord record);
// Touch only the two clocks. A shifted front registration can follow its
// unique ID. Parked and duplicate records require the original occurrence.
bool phantom_core_touch(PhantomCore *, bool parked, size_t offset, size_t space, size_t slot,
                        PhantomID id, double touched, double awake);
void phantom_core_focus(PhantomCore *, const PhantomID *);
// Count requests a full ID removal.
size_t phantom_core_remove_slot(const PhantomCore *, PhantomID id, size_t count);

typedef struct PhantomParkedPage PhantomParkedPage;
typedef struct {
    PhantomID id, nest;
    uintptr_t object, folder;
    bool pinned, kept, open;
} PhantomParkedCell;
typedef struct {
    PhantomParkedPage *replacement;
    size_t front;
} PhantomParkedProbe;
PhantomParkedProbe phantom_parked_probe(const PhantomParkedPage *previous,
    const PhantomParkedCell *cells, size_t count, size_t resident,
    const PhantomPair *pairs, size_t pair_count, PhantomID active, bool selected);
void phantom_parked_free(PhantomParkedPage *page);

size_t phantom_core_find(const PhantomCore *, PhantomID id);
// Page keys are transient identity tokens, zero when a tab has no page.
// Resolve ambiguous transfers against the live window in dictionary order.
typedef struct { size_t space, slot; bool found, ambiguous; } PhantomOwnerSlot;
PhantomOwnerSlot phantom_core_page(const PhantomCore *, bool parked, uintptr_t page);
PhantomOwnerSlot phantom_core_parked(const PhantomCore *, PhantomID id);
// Gathered IDs form a set. With focus, emit row order. Without it, resolve one
// slot per surviving ID. Returns the total even for a count-only request.
size_t phantom_core_picks(const PhantomCore *, const PhantomID *, size_t count,
                          bool with_focus, size_t *slots, size_t capacity);
typedef struct { size_t first, count; } PhantomSelection;
// A null endpoint selects the entire front row.
PhantomSelection phantom_core_range(const PhantomCore *, const PhantomID *endpoint);
// -1 before, +1 after, 0 others. first is the boundary slot for side commands.
PhantomSelection phantom_core_bulk(const PhantomCore *, const PhantomID *, size_t count,
                                   int8_t side, size_t *slots, size_t capacity);
size_t phantom_core_recent(const PhantomCore *, bool all, PhantomHit *, size_t capacity);
size_t phantom_core_activity(const PhantomCore *, bool parked, bool shells, PhantomHit *, size_t capacity);
// Live row order. The borrowed slice expires on the next core mutation.
const size_t *phantom_core_shared(const PhantomCore *, size_t *count);
size_t phantom_core_back(const PhantomCore *, PhantomID leaving, bool live, size_t *, size_t capacity);

typedef struct { double used; size_t bytes, slot; bool busy, hold; } PhantomSurface;
void phantom_residency(PhantomSurface *, size_t count, size_t minimum, size_t budget);
typedef struct { uint8_t action; bool reset; } PhantomPressurePlan;
PhantomPressurePlan phantom_pressure(int32_t level, double elapsed, double expiry);
typedef struct { PhantomID id; size_t slot; } PhantomJob;
// Returns required capacity. No partial result on overflow.
size_t phantom_core_due(const PhantomCore *, double now, double wait, bool pressure,
                        const PhantomID *excluded, size_t count, const size_t *order, size_t spaces,
                        PhantomHit *, size_t capacity);
size_t phantom_core_child(const PhantomCore *, PhantomID opener, size_t start);
size_t phantom_contenders(PhantomSleeper *, size_t count);
typedef struct { size_t slot; uint64_t token; bool pending; } PhantomProbe;
bool phantom_core_enqueue(PhantomCore *, const PhantomID *ids, size_t count);
PhantomProbe phantom_core_take(PhantomCore *, size_t width);
bool phantom_core_complete(PhantomCore *, uint64_t token);
void phantom_core_cancel(PhantomCore *);
size_t phantom_moves(const PhantomID *, size_t old_count, const PhantomID *, size_t new_count, PhantomJob *);
typedef struct { double fraction; bool known, started; } PhantomTransferStep;
double phantom_gauge(const PhantomTransferStep *, size_t count);
typedef struct { size_t key; uint8_t kind; } PhantomAction;
size_t phantom_partition(const PhantomAction *, size_t count, size_t room, size_t tail, size_t cap, size_t *ends);

// SwiftTerm's pinned Unicode tables are copied once. No input text is retained.
bool phantom_unicode(const uint8_t *width_index, size_t wi, const uint8_t *widths, size_t w,
                     const uint8_t *break_index, size_t bi, const uint8_t *breaks, size_t b);
typedef struct { size_t bytes, columns; } PhantomGlyphs;
// At most 256 scalars, including a lead split over two reads. Capacity is in cells.
PhantomGlyphs phantom_glyphs(const uint8_t *prefix, size_t pending, const uint8_t *data, size_t n,
                            uint32_t previous, bool ascii, uint64_t style, uint64_t *out, size_t capacity);
// The destination is an initialized page of 64-bit packed cells. Only cells
// in the run and both sides of a split wide character can change.
void phantom_ascii_cells(uint64_t *row, size_t width, size_t x, const uint8_t *, size_t n, uint64_t style);
size_t phantom_put_cells(uint64_t *row, size_t width, size_t x, size_t available,
                         const uint64_t *glyphs, size_t n);
// Live arenas own identifier indexes. Snapshots share immutable scalar
// data and can only extend their prefix from the original live arena.
typedef struct PhantomArena PhantomArena;
typedef struct { const uint32_t *values; size_t count; } PhantomScalars;
PhantomArena *phantom_arena_new(size_t styles, size_t clusters);
PhantomArena *phantom_arena_snapshot(const PhantomArena *);
void phantom_arena_free(PhantomArena *);
bool phantom_arena_sync(PhantomArena *, const PhantomArena *source);
bool phantom_arena_covers(const PhantomArena *, const PhantomArena *source);
intptr_t phantom_arena_style(PhantomArena *, uint64_t first, uint64_t second);
// Start after a plain CSI m. Each end is an absolute input offset, including
// any text printed with that style. Zero leaves dispatch to the caller.
typedef struct { size_t end, length, ascii; uint64_t colons; uint16_t style; } PhantomStyledRun;
size_t phantom_style_runs(const PhantomArena *, uint16_t style, const intptr_t *parameters, size_t count,
                          uint64_t colons, const uint8_t *input, size_t size, size_t position,
                          PhantomStyledRun *runs, size_t capacity);

// Commit a whole prefix of cached SGR runs without crossing a row boundary.
typedef struct { size_t runs, columns, writes; } PhantomStyledEdit;
PhantomStyledEdit phantom_styled_row(uint64_t *row, size_t width, size_t x, size_t room,
                                     uint8_t semantic, const uint8_t *input, size_t size,
                                     const PhantomStyledRun *runs, size_t count);

uint32_t phantom_arena_intern(PhantomArena *, const uint32_t *, size_t count);
size_t phantom_arena_count(const PhantomArena *);
// Borrow until the arena is released.
PhantomScalars phantom_arena_cluster(const PhantomArena *, uint32_t id);

// Each page owns a fixed-size allocation. Only pass the unmodified pair
// to free, exactly once. Copy permits overlapping ranges in the same page.
typedef struct { uint64_t *base; size_t count; } PhantomCells;
bool phantom_same_row(PhantomCells, PhantomCells);
PhantomCells phantom_cells_new(PhantomCells source, size_t width, uint64_t fill);
void phantom_cells_free(PhantomCells);
bool phantom_cells_fill(PhantomCells, size_t start, size_t n, uint64_t fill);
bool phantom_cells_copy(PhantomCells dst, size_t to, PhantomCells src, size_t from, size_t n);
bool phantom_cells_any(PhantomCells, const PhantomArena *);
typedef struct { size_t clusters; bool blink; } PhantomRowFeatures;
PhantomRowFeatures phantom_row_features(PhantomCells, const PhantomArena *, size_t cols, size_t *columns);
bool phantom_cells_seam(PhantomCells, size_t column);
intptr_t phantom_cells_shift(PhantomCells, size_t pos, size_t n, size_t margin, uint64_t fill, bool insert);
size_t phantom_text_end(const uint64_t *, size_t width, const PhantomArena *);
// One entry per display column. A nonzero length starts a narrow text run.
// Inputs and both output arrays are disjoint. True means the whole row is plain.
bool phantom_paint_spans(PhantomCells, size_t cols, const size_t *edges, size_t edge_count,
                         uint8_t *bytes, size_t *lengths);
// UTF-16 continuation ranges are relative to a single rendered segment.
typedef struct { size_t start, count; } PhantomContinuation;
typedef struct { size_t before; uint64_t continuations; } PhantomOrdinalBlock;
bool phantom_cell_ordinals(size_t units, const PhantomContinuation *ranges, size_t count,
                           PhantomOrdinalBlock *blocks, size_t capacity);

// Previous snapshot and current PTY line, in screen order. The output
// prefix is a sequence of exchanges to perform in the returned order.
typedef struct {
    uint64_t previous, generation, current, updated;
    size_t donor, target;
} PhantomSnapshotMatch;
size_t phantom_snapshot_scroll(PhantomSnapshotMatch *rows, size_t count, intptr_t old_first,
                               intptr_t old_trim, intptr_t first, intptr_t trim);

// End is exclusive. Returns the full UTF-8 length, including when capacity
// was too small. The caller discards the partial result in that case.
size_t phantom_row_utf8(PhantomCells, const PhantomArena *, size_t start, size_t end,
                        bool trim, bool skip_wide, bool spaces, uint8_t *out, size_t capacity);
typedef struct { const void *cells; size_t count; } PhantomGridRow;
size_t phantom_reflow(const PhantomGridRow *, size_t count, size_t columns, size_t *lengths, size_t capacity);
// Target capacity and height, live row count, and positions before a resize.
typedef struct { intptr_t count, capacity, height, base, display, cursor, saved; } PhantomTerminalViewport;
typedef struct { size_t push, pop, trim; } PhantomRowChange;
typedef struct { size_t at, count; } PhantomReflowRun;
PhantomRowChange phantom_resize_rows(PhantomTerminalViewport *, intptr_t old_height);
size_t phantom_reflow_compact(PhantomTerminalViewport *, const PhantomReflowRun *, size_t runs, size_t *slots);
void phantom_reflow_insert(PhantomTerminalViewport *, intptr_t extra, intptr_t pending);
size_t phantom_reflow_layout(const PhantomReflowRun *, size_t runs, size_t original, size_t *slots, size_t count);
void phantom_reflow_seams(const size_t *lengths, size_t rows, const size_t *seams, size_t nseams, bool *soft);

size_t phantom_scan(const uint8_t *, size_t count, uint8_t mode, uint8_t value);
typedef struct { size_t slot, head, count; } PhantomRing;
PhantomRing phantom_ring(size_t head, size_t count, size_t capacity, bool append, size_t trim);

// Optional booleans use 0 absent, 1 false, 2 true. A span addresses
// UTF-8 bytes, folder steps or list elements as noted at the field.
typedef struct { size_t start, length; bool present; } PhantomText;

// Sources end at exclusive offsets in one UTF-8 buffer. The skip predicate
// borrows one candidate line only for the duration of the call.
typedef struct { size_t end; bool trusted; } PhantomFilterSource;
typedef bool (*PhantomIsSkip)(const uint8_t *, size_t);
typedef struct {
    const uint8_t *data; size_t size;
    const PhantomText *lists; size_t count;
    PhantomText sites, skips;
    size_t rules, exceptions, skipped, left, hiding;
    bool valid;
} PhantomFilterResult;
typedef struct PhantomCompiled PhantomCompiled;
// NULL requests compatibility conversion. valid=false rejects a list plan.
// All result spans borrow the returned owner until phantom_filters_free.
PhantomCompiled *phantom_compile_filters(const uint8_t *, size_t, const PhantomFilterSource *, size_t,
                                         size_t per_list, size_t cap, PhantomIsSkip, PhantomFilterResult *);
void phantom_filters_free(PhantomCompiled *);

// Coarse userscript host eligibility only. The host enforces profile,
// private mode, trials and the exact per-document URL rules.
typedef struct PhantomScriptSitesIndex PhantomScriptSitesIndex;
typedef struct { size_t slot, end; uint8_t kind; } PhantomScriptScope;
typedef struct { const size_t *slots; size_t count; bool supported; } PhantomScriptHits;
PhantomScriptSitesIndex *phantom_script_sites_new(const uint8_t *, size_t length,
                                                   const PhantomScriptScope *, size_t count, size_t records);
void phantom_script_sites_free(PhantomScriptSitesIndex *);
// Slots are borrowed until the next lookup or free.
PhantomScriptHits phantom_script_sites_lookup(PhantomScriptSitesIndex *, const uint8_t *host, size_t length, bool present);

// Trusted top-document urlskip. Spans address the caller's ASCII rule.
typedef struct { PhantomText name, value; } PhantomSkipOption;
typedef struct { PhantomText pattern; size_t count; bool exception; } PhantomSkipLine;
PhantomSkipLine phantom_skip_parts(const uint8_t *, size_t, PhantomSkipOption *, size_t capacity);
// Kinds: hash, https, base64, safe base64, URI component, blocked,
// positional parameter, native regular expression, named parameter.
typedef struct { PhantomText value; size_t position; uint8_t kind; } PhantomSkipStep;
size_t phantom_skip_steps(const uint8_t *, size_t, PhantomSkipStep *, size_t capacity);
typedef struct { size_t slot, end; bool excluded; } PhantomSkipDomain;
typedef struct PhantomSkipIndex PhantomSkipIndex;
// An immutable index owns its domains. Candidates retain source order.
PhantomSkipIndex *phantom_skip_index(const uint8_t *, size_t, const PhantomSkipDomain *, size_t, size_t rules);
void phantom_skip_free(PhantomSkipIndex *);
size_t phantom_skip_candidates(const PhantomSkipIndex *, const uint8_t *, size_t, size_t *out, size_t capacity);
// Returns bytes written, -1 for a failed step or -2 for native handling.
intptr_t phantom_skip_transform(uint8_t kind, size_t position, const uint8_t *name, size_t name_size,
                               const uint8_t *input, size_t size, uint8_t *out, size_t capacity);

typedef struct {
    PhantomText url, title, pin, name, id, home, home_title, engine;
    size_t detail; // one-based index, zero for a plain tab
    double seen, depth;
    intptr_t visits;
    bool has_seen, has_depth, has_visits;
    uint8_t kept, shared;
} PhantomEntry;
typedef struct { PhantomText id, name, mark, color; uint8_t open; } PhantomSavedStep;
typedef struct { PhantomText text; bool loud, gone; } PhantomSaid;
typedef struct {
    PhantomText source, host, query, show, hidden; // show and hidden index items
    intptr_t days;
    bool has_days;
} PhantomLive;
typedef struct {
    PhantomText key, words, seen, folder;
    PhantomSaid said, heard;
    double came;
    bool has_came;
    uint8_t yours, moved, news;
} PhantomLiveMark;
typedef struct {
    PhantomText folder, name, search, custom_mark, mark, color, path; // path indexes steps
    uint8_t open, today, ordinary, linked;
    PhantomLive feed;
    PhantomLiveMark live;
} PhantomDetail;
typedef struct { intptr_t first, second; double share; } PhantomSavedPair;
typedef struct {
    const uint8_t *data; size_t size;
    const PhantomEntry *tabs; size_t count;
    const PhantomSavedPair *pairs; size_t npairs;
    const PhantomDetail *details; size_t ndetails;
    const PhantomSavedStep *steps; size_t nsteps;
    const PhantomText *items; size_t nitems;
    intptr_t active;
    uint8_t nothing;
    bool has_pairs;
} PhantomSession;
typedef struct { uint8_t *data; size_t len; } PhantomBytes;
PhantomBytes phantom_encode(const PhantomSession *);
// Window-independent metadata for change detection. Release with phantom_bytes_free.
PhantomBytes phantom_kept_marks(const PhantomSession *);
void phantom_bytes_free(PhantomBytes);
// Successful decode lends an immutable snapshot until its owner is freed.
typedef struct PhantomDecoded PhantomDecoded;
PhantomDecoded *phantom_decode(const uint8_t *, size_t, PhantomSession *);
void phantom_decoded_free(PhantomDecoded *);

// Only the host reads, quarantines, writes or deletes files. A file slot
// always indexes the original directory listing. Name ends are exclusive.
typedef struct { size_t slot; PhantomID id; } PhantomSessionFile;
typedef struct { PhantomID id, owner; size_t profile; bool own, linked, joined; } PhantomProfileOwner;
void phantom_profile_owners(PhantomProfileOwner *, size_t count);
size_t phantom_space_slots(const PhantomID *, size_t count, const PhantomID *excluded, size_t nexcluded, size_t *order);
size_t phantom_session_name(PhantomID space, PhantomID first, PhantomID window, bool has_window, uint8_t *out, size_t capacity);
// Modes: 0 recovery, 1 infer Spaces setting, 2 erase window rows of target.
size_t phantom_session_files(const uint8_t *, size_t bytes, const size_t *ends, size_t count,
                              uint8_t mode, PhantomID first, PhantomID target, PhantomSessionFile *);

// The shared list precedes the window row. A missing identity uses key zero.
// A choice can keep shared metadata but restore another tab's local page.
typedef struct { size_t key, place; bool pinned, kept, shared, local_terminal; } PhantomSessionItem;
typedef struct { size_t record, page; } PhantomChoice;
typedef struct {
    size_t count, npairs, keyed, strays;
    intptr_t active;
    bool selected;
} PhantomJoined;
PhantomJoined phantom_reconcile(uint8_t mode, bool today, const PhantomSessionItem *, size_t count, size_t prefix,
                                 const PhantomSavedPair *, size_t npairs, size_t pin_pairs, intptr_t active, bool selected,
                                 PhantomChoice *, PhantomSavedPair *);

// Live rows are distinct from saved rows. Row slots come first in order,
// followed by slots in the incoming list. Tabs stay owned by the window.
typedef struct {
    PhantomID id, key;
    bool listed, shared, pinned, kept, asleep, front, mirrored;
    uint8_t action; // 0 unchanged, 1 discard asleep, 2 demote, 3 close live, 4 detach key
} PhantomKeptTab;
typedef struct {
    PhantomID key;
    bool identified, canonical, pinned, kept;
    intptr_t reuse; // -1 creates a copy, missing identifiers are skipped
    bool restore;
} PhantomKeptEntry;
typedef struct { size_t count; bool clear_front; } PhantomKeptPlan;
// Buffers for order and keep_pairs have room for count + entries and npairs.
PhantomKeptPlan phantom_follow_kept(PhantomKeptTab *, size_t count, PhantomKeptEntry *, size_t entries,
                                     const PhantomPair *, size_t npairs, bool today, size_t *order, bool *keep_pairs);
size_t phantom_keep_own_today(PhantomKeptTab *, size_t count, const PhantomPair *, size_t npairs, size_t *order);

// Live shared pins. No page, store or object reference crosses this boundary.
typedef struct {
    PhantomID key;
    size_t start, length;
    bool has_address, has_key, asleep, front, dropped, restore;
    intptr_t reuse;
} PhantomPin;
void phantom_pin_order(const PhantomID *, size_t count, const PhantomID *order, size_t norder, size_t *out);
// The local pool precedes incoming entries. Modes: merge, share, follow.
bool phantom_pin_match(PhantomPin *, size_t count, size_t pool, const uint8_t *, size_t bytes, uint8_t mode, bool addresses);
// Local pairs precede incoming pairs. Modes: join, follow, partition.
void phantom_pin_pairs(const PhantomID *, size_t count, const PhantomPair *, size_t pairs, size_t local,
                       uint8_t mode, bool *keep);

// Visible cells refer to current front-row slots. A zero capacity asks for the count.
size_t phantom_core_pin_grid(PhantomCore *, size_t *slots, size_t capacity);
intptr_t phantom_core_pin_target(PhantomCore *, intptr_t cell, intptr_t from);
typedef struct {
    size_t first, second, shared_end;
    intptr_t cell;
    bool has_cell, pin, shared, shows_shared;
} PhantomPinPlacement;
typedef struct { size_t copy, home; } PhantomPinSwap;
bool phantom_pin_place(PhantomCore *, size_t count, PhantomPinPlacement, size_t *order);
bool phantom_pin_copies(size_t count, const PhantomPinSwap *, size_t swaps, size_t *order);
size_t phantom_pin_members(const PhantomID *, size_t count, const PhantomPair *, size_t pairs, size_t *indices);

// Stage presentation. The process-wide set holds only pending tab IDs
// and monotonic timestamps. The views and every pixel stay in AppKit.
typedef struct PhantomStageOpenings PhantomStageOpenings;
typedef struct { PhantomID id; double time; } PhantomStageOpening;
PhantomStageOpenings *phantom_stage_openings_new(void);
void phantom_stage_openings_free(PhantomStageOpenings *);
void phantom_stage_openings_mark(PhantomStageOpenings *, PhantomID, double now);
bool phantom_stage_openings_check(PhantomStageOpenings *, const PhantomID *owner, double now, bool consume);
size_t phantom_stage_openings_copy(const PhantomStageOpenings *, PhantomStageOpening *, size_t capacity);
void phantom_stage_openings_restore(PhantomStageOpenings *, const PhantomStageOpening *, size_t count);
bool phantom_stage_still(bool held, bool previewing, bool device, bool away, double width_delta, double height_delta);
typedef struct { bool asleep, blank, gone, floating, device, failed, untrusted, covered; } PhantomStageTarget;
bool phantom_stage_switch(PhantomStageTarget);
typedef struct { bool opened, web, remote; } PhantomStagePlan;
PhantomStagePlan phantom_stage_plan(bool opening, bool still, bool leaving, bool webkit, bool chromium);
typedef struct { double settled, refreshed; bool pending; } PhantomStageClock;
typedef struct { double wait; bool capture; } PhantomStageTick;
PhantomStageTick phantom_stage_refresh(PhantomStageClock *, double now, double delay, bool tick, bool ready);

// Field records own their bytes. The tab lends its record only for open_pages.
typedef struct PhantomPageName PhantomPageName;
PhantomPageName *phantom_page_name(const uint8_t *, size_t, const uint8_t *, size_t);
void phantom_page_name_free(PhantomPageName *);
typedef struct { const PhantomPageName *name; double touched; bool here, loose; } PhantomOpenPage;
typedef struct { size_t count; bool named; } PhantomPageMatches;
// Output has six slots, three for this space and three for elsewhere.
PhantomPageMatches phantom_open_pages(const PhantomOpenPage *, size_t, const uint8_t *, size_t, size_t *);

// One append-only ASCII field edit. A replacement, deletion or change of
// privacy scope starts a new walk. No tab pointer or query text is kept.
typedef struct PhantomQueryWalk PhantomQueryWalk;
PhantomQueryWalk *phantom_query_walk_new(void);
void phantom_query_walk_free(PhantomQueryWalk *);
PhantomPageMatches phantom_query_walk_match(PhantomQueryWalk *, const PhantomOpenPage *, size_t count,
                                            const uint8_t *query, size_t length, size_t *six_slots);

// One zero-initialized presentation clock per page, using media time.
// 0 wake, 1 WebKit arrival, 2 Chromium arrival, 3 scroll,
// 4 confirm color, 5 supersede confirmation.
typedef struct {
    double arrived, still, last_scroll, scroll_check, confirmation;
    uint8_t step;
    bool chromium;
} PhantomPageUpdateState;
typedef struct { double deadline; bool arrival, scroll, confirm; } PhantomPageUpdate;
PhantomPageUpdate phantom_page_update(PhantomPageUpdateState *, uint8_t event, double now);
typedef struct {
    uint64_t serial, running;
    double since;
    bool waiting, fresh, confirming;
} PhantomPageProbe;
typedef struct {
    uint64_t ticket;
    double retry_after;
    bool accept, again, fresh, confirming;
} PhantomPageProbePlan;
// 0 reset, 1 request, 2 reply, 3 timeout.
PhantomPageProbePlan phantom_page_probe(PhantomPageProbe *, uint8_t event, uint64_t ticket, double now,
                                    bool fresh, bool confirming);
typedef struct {
    uint64_t serial, preview, reading;
    double preview_at, reading_at;
    uint8_t kind, waiting;
} PhantomSampleState;
typedef struct { uint64_t ticket; uint8_t start; bool accept; } PhantomSamplePlan;
// 0 reply, 1 lightness, 2 color strip, 3 immediate preview, 4 navigation, 5 hidden.
PhantomSamplePlan phantom_page_sample(PhantomSampleState *, uint8_t event, uint64_t ticket, double now);
// Premultiplied sRGB RGBA, sampled synchronously. NaN means no shade.
double phantom_page_lightness(const uint8_t *rgba, size_t bytes);
typedef struct { double red, green, blue; bool valid; } PhantomPageRGB;
PhantomPageRGB phantom_page_tone(const uint8_t *rgba, size_t bytes, size_t width, size_t height);

// One primary window. Each pin_end is a cumulative UTF-8 byte count.
typedef struct PhantomShape PhantomShape;
typedef struct { PhantomID id; size_t pin_end; bool kept; } PhantomShapeMember;
PhantomShape *phantom_shape_new(void);
void phantom_shape_free(PhantomShape *);
bool phantom_shape_check(PhantomShape *, const PhantomShapeMember *, size_t count,
                         const uint8_t *pins, size_t length, bool save);

// Requests borrow the exact destination file key. The caller serializes all
// access and retains the native row for each ticket through its batch.
typedef struct PhantomSaves PhantomSaves;
typedef struct { uint64_t ticket; bool schedule; } PhantomSaveOffer;
typedef struct { uint64_t ticket; bool first; } PhantomSaveStep;
PhantomSaves *phantom_saves_new(void);
void phantom_saves_free(PhantomSaves *);
PhantomSaveOffer phantom_saves_offer(PhantomSaves *, const uint8_t *key, size_t size, bool isolated);
uint64_t phantom_saves_pending(const PhantomSaves *, const uint8_t *key, size_t size);
void phantom_saves_seal(PhantomSaves *);
// Take one batch per scheduled callback. Each first step starts a file.
// Remaining steps for that file are used only if its newer writes fail.
size_t phantom_saves_count(const PhantomSaves *);
size_t phantom_saves_take(PhantomSaves *, PhantomSaveStep *, size_t capacity);
void phantom_saves_finished(PhantomSaves *, const uint8_t *key, size_t size, uint64_t ticket);

typedef struct PhantomSavedNames PhantomSavedNames;
typedef struct { size_t key; bool matched; } PhantomSavedOverlap;
PhantomSavedNames *phantom_saved_index(const uint8_t *, size_t,
    const size_t *ends, const size_t *keys, size_t count);
void phantom_saved_names_free(PhantomSavedNames *);
// Matches only suppress overlapping places after applying the current window's exclusions.
size_t phantom_saved_batch(PhantomSavedNames *, const uint8_t *, size_t,
    const size_t *excluded, size_t excluded_count, PhantomSavedOverlap *places, size_t place_count,
    size_t *out, size_t capacity);

// Fields are consecutive slices of the catalog. Lists use a zero separator.
typedef struct { size_t title, words, aliases, layouts, asks; } PhantomCommandEnds;
void phantom_commands(const uint8_t *, size_t, const PhantomCommandEnds *, size_t,
                      const uint8_t *, size_t, const uint8_t *, size_t, double *);

// Command field plans borrow scores and local equality tokens only.
// All indices are relative to the current keystroke.
void phantom_offer_actions(const double *, size_t count, size_t *order);
typedef struct { bool blocked, completion; } PhantomOfferPlace;
size_t phantom_offer_places(const PhantomOfferPlace *, size_t count, size_t open, size_t *order);
// One route per remote tab followed by one per place. Source is the
// corresponding place slot, or SIZE_MAX for a new destination.
typedef struct { size_t source; bool use; } PhantomOfferRoute;
void phantom_offer_routes(const size_t *remote, size_t tabs, const size_t *places, size_t count, PhantomOfferRoute *);
typedef struct {
    size_t site, word;
    uint8_t exact;
    bool search, under, kept, place, engine, reader, leading;
} PhantomOfferRow;
typedef struct { size_t count; intptr_t lead; bool changed; } PhantomOfferPlan;
PhantomOfferPlan phantom_offer_order(const PhantomOfferRow *, size_t count, size_t local, intptr_t lead,
                                     size_t shown, size_t places_first, size_t *order);

double phantom_word_score(const uint8_t *, size_t, const uint8_t *, size_t, const uint8_t *, size_t);
size_t phantom_bookmarks(const uint8_t *, size_t, const size_t *, size_t, const uint8_t *, size_t, size_t *);
bool phantom_poll(double last, double now, bool periodic);

// Under SwiftTerm's signal lock. Event bits follow FrameDriverSignal.Events.
typedef struct {
    uint8_t pending;
    bool scheduled, running, suspended, defer_updates, shutdown;
} PhantomTerminalSignal;
bool phantom_terminal_publish(PhantomTerminalSignal *, uint8_t events, bool connected);
uint8_t phantom_terminal_take(PhantomTerminalSignal *);

bool phantom_core_gather(PhantomCore *, const PhantomTreeTab *, size_t, const size_t *, size_t,
                         const PhantomID *, size_t, size_t *);
// Allow three slots per visible ID plus two for the window's recent tabs.
size_t phantom_core_near(const PhantomCore *, const PhantomID *, size_t visible, size_t *, size_t capacity);

bool phantom_core_splice(PhantomCore *, size_t previous, size_t at, size_t removed, const PhantomRecord *, size_t added);
// The object identity tokens in this slice are borrowed for this edit only.
typedef struct { PhantomID id; uintptr_t outgoing, incoming; } PhantomRowMove;
bool phantom_core_reorder(PhantomCore *, size_t total, size_t start, const PhantomRowMove *, size_t count);
typedef struct { size_t pins, kept, loose; } PhantomRowCounts;
PhantomRowCounts phantom_core_counts(const PhantomCore *);
size_t phantom_core_place(const PhantomCore *, size_t source, bool paired, bool at_end);
void phantom_core_left(PhantomCore *, const PhantomID *, size_t limit);
void phantom_core_unlisted(PhantomCore *, const PhantomID *, size_t count);
size_t phantom_core_history(const PhantomCore *, bool open_only, PhantomID *, size_t capacity);

// One zero-initialized display state per shell. command and report encode
// missing (0), empty (1) or visible (2) text. state uses phantom_indicator.
typedef struct { int32_t said_by; uint8_t state; bool unseen; } PhantomDisplayState;
typedef struct {
    int32_t group;
    uint8_t state, command, report;
    bool assigning, said, agent;
} PhantomDisplayEvent;
// title 0 folder, 1 program status, 2 owned window title, 3 agent, 4 command.
typedef struct { uint8_t title, pose; bool running, unseen; } PhantomDisplayResult;
PhantomDisplayResult phantom_display_event(PhantomDisplayState *, PhantomDisplayEvent, bool active);
bool phantom_display_same_title(const uint8_t *input, size_t length, const uint8_t *shown,
                                 size_t size, uint8_t (*classify)(uint32_t));

// Borrow a Darwin vnode path and the displayed UTF-8 folder. -1 means unchanged.
intptr_t phantom_watch_directory(const void *path, size_t capacity, const uint8_t *shown, size_t length);
bool phantom_watch_refresh(PhantomDisplayState previous, int32_t group, uint8_t status,
                           bool command, bool assigning, bool title_changed);

// Navigation rules own only normalized rule bytes. host and end are exclusive
// offsets. Patterns occupy the second slice. Order maps display to source.
typedef struct PhantomLinkRouteIndex PhantomLinkRouteIndex;
typedef struct { size_t host, end; intptr_t order; bool pattern; } PhantomLinkRule;
PhantomLinkRouteIndex *phantom_link_routes_new(const uint8_t *, size_t length, const PhantomLinkRule *,
                                              size_t count, bool manual, size_t *order);
void phantom_link_routes_free(PhantomLinkRouteIndex *);
// Display slot, count on miss, SIZE_MAX to use the host's Unicode matcher.
size_t phantom_link_routes_best(const PhantomLinkRouteIndex *, const uint8_t *host, size_t host_len,
                               const uint8_t *path, size_t path_len, const uint8_t *pattern_host, size_t pattern_len,
                               const uint8_t *query, size_t query_len);

// One zero-initialized window state. Progress, captions, chapters and
// subtitle selection own separate tickets. Zero means no page request.
typedef struct {
    uint64_t serial, progress, words, chapters, subtitles;
    double progress_at, words_at, chapter_at, choice_at, length;
    uint8_t tries;
    bool odd, choosing;
} PhantomMediaState;
typedef struct { uint64_t chapters, subtitles; bool fresh; } PhantomMediaTracks;
bool phantom_media_tick(PhantomMediaState *, bool watched, bool held);
double phantom_caption_delay(PhantomMediaState *, double now, bool playing, bool refresh);
bool phantom_media_captions(PhantomMediaState *, bool available, bool visible, bool enabled);
// 0 progress, 1 caption text, 2 chapter list, 3 subtitle tracks or choice.
uint64_t phantom_media_read(PhantomMediaState *, uint8_t channel, double now, double settling);
bool phantom_media_settle(PhantomMediaState *, uint8_t channel, uint64_t ticket);
PhantomMediaTracks phantom_media_tracks(PhantomMediaState *, double now, double length, bool empty, bool near);
void phantom_media_reset(PhantomMediaState *, bool progress_only);

// Reconcile a native duration or a page clock without crossing native
// titles, artwork, URLs or view handles over the boundary.
typedef struct {
    double duration, elapsed, stamp, behind, span;
    bool playing, live, ad, quiet, catching, loops, next, previous;
} PhantomTuneClock;
typedef struct {
    double elapsed, duration, edge, start;
    bool live, ad, muted, waiting, loops, next, previous;
} PhantomTuneReading;
typedef struct {
    PhantomTuneClock clock;
    bool changed, page_media;
} PhantomTuneUpdate;
PhantomTuneUpdate phantom_tune_page(PhantomTuneClock, PhantomTuneReading, double now, double near_edge);
PhantomTuneUpdate phantom_tune_native(PhantomTuneClock, double duration, bool page_media);

// Folder slots identify live objects for this refresh only. SIZE_MAX
// means no folder or parent. Rust writes the settled memberships in place.
typedef struct { size_t parent; bool today, ordinary, permanent, live; } PhantomFolderNode;
typedef struct {
    PhantomID id;
    size_t folder;
    bool kept, pin, visitor, bench, unavailable, live, task, detach;
} PhantomFolderMember;
typedef struct { bool changes, line, keeping; size_t tasks; } PhantomFolderSummary;
PhantomFolderSummary phantom_folder_settle(PhantomFolderNode *, size_t nodes, PhantomFolderMember *, size_t count,
                                           const PhantomPair *, size_t pairs, size_t depth);

typedef struct { size_t start, count; } PhantomSlotSpan;
typedef struct {
    PhantomID id;
    PhantomSlotSpan path, today;
    size_t run, slot;
    bool kept, shown, more;
} PhantomSlotTab;
typedef struct { PhantomSlotSpan ahead, tail; size_t slot; } PhantomSlotFolder;
typedef struct { PhantomSlotSpan block, today; size_t line, new_tab, line_rows; } PhantomSlotPlan;
bool phantom_folder_slots(PhantomSlotTab *, size_t count, PhantomSlotFolder *, size_t folders,
                          const size_t *paths, size_t length, const PhantomPair *, size_t pairs,
                          PhantomSlotPlan plan);

// Ctrl+Tab freezes value records in Rust. A deck's hits remain valid until
// open, drop or free. A page change retires its outstanding picture tickets.
typedef struct PhantomSwitchWalkState PhantomSwitchWalkState;
typedef struct { const PhantomHit *hits; size_t count; } PhantomSwitchDeck;
PhantomSwitchWalkState *phantom_switch_walk_new(void);
void phantom_switch_walk_free(PhantomSwitchWalkState *);
PhantomSwitchDeck phantom_switch_walk_open(PhantomSwitchWalkState *, const PhantomCore *, bool all, size_t capacity);
PhantomSwitchDeck phantom_switch_walk_drop(PhantomSwitchWalkState *, size_t index);
bool phantom_switch_walk_page(PhantomSwitchWalkState *, size_t lower, size_t upper);
uint64_t phantom_switch_walk_request(PhantomSwitchWalkState *, size_t index);
bool phantom_switch_walk_settle(PhantomSwitchWalkState *, size_t index, uint64_t ticket);

// Dynamic command destinations. Each name ends before a single space.
// The last name ends one target. The byte buffer is scratch for one pass.
// Hits stay in catalog order. Score -1 requests native Unicode matching.
// SIZE_MAX rejects malformed ranges or a mismatched target count.
typedef struct { size_t end; bool last; } PhantomTargetName;
typedef struct { size_t slot; double score; } PhantomTargetHit;
size_t phantom_target_search(uint8_t *bytes, size_t length, const PhantomTargetName *, size_t names,
                             const uint8_t *typed, size_t typed_len, const uint8_t *exact, size_t exact_len,
                             PhantomTargetHit *, size_t targets);

// The host resolves ownership first. Owner zero denotes a terminal, using
// the phantom_indicator states. Site zero never joins another line.
typedef struct {
    uint64_t owner;
    size_t site;
    double touched, idle;
    uint8_t terminal;
    bool tab, handoff, live, attached, matched, shell;
} PhantomActivityItem;
typedef struct { size_t first, total; bool asking; } PhantomActivitySummary;
// Part 0 needs you, 1 working, 2 earlier. start/count span the members
// buffer, whose values and lead are original input slots.
typedef struct { size_t lead, start, count; uint8_t part; } PhantomActivityGroup;
PhantomActivitySummary phantom_activity_summary(const PhantomActivityItem *, size_t count, double rest);
// Each output buffer holds count entries. Both calls return groups written.
size_t phantom_activity_workers(const PhantomActivityItem *, size_t count, double rest,
                                PhantomActivityGroup *groups, size_t *members);
size_t phantom_activity_lines(const PhantomActivityItem *, size_t count, double rest,
                              PhantomActivityGroup *groups, size_t *members);

typedef struct { size_t count, at, lower, upper; } PhantomCursor;
PhantomCursor phantom_begin(size_t count, bool leads, intptr_t by, size_t page);
PhantomCursor phantom_advance(PhantomCursor, intptr_t by, size_t columns, size_t page);
PhantomCursor phantom_pick(PhantomCursor, size_t index, bool remove, size_t page);
typedef struct { PhantomID id; intptr_t attempt; bool pending; } PhantomHold;
intptr_t phantom_hold(PhantomHold *, const PhantomID *);
bool phantom_holds(const PhantomHold *, const PhantomID *, intptr_t attempt);

// One scheduler per native cleanup owner. Identity is (tab, task generation).
// The host keeps tabs, URLs and permission checks. Zero interval disables checks.
typedef struct PhantomAgentCleanupState PhantomAgentCleanupState;
typedef struct {
    PhantomPair identity;
    uint64_t request;
    bool immediate, looked, blocked, loading;
} PhantomAgentObservation;
PhantomAgentCleanupState *phantom_agent_cleanup_new(void);
void phantom_agent_cleanup_free(PhantomAgentCleanupState *);
void phantom_agent_cleanup_scan(PhantomAgentCleanupState *, PhantomAgentObservation *, size_t count,
                                double now, double interval, bool sweep);
void phantom_agent_cleanup_reset(PhantomAgentCleanupState *, double now);
bool phantom_agent_cleanup_acted(PhantomAgentCleanupState *, PhantomPair identity, double now);
// Page answer: 0 unknown, 1 clear, 2 busy. Result: 0 keep, 1 close after
// the interval, 2 immediate subagent close.
uint8_t phantom_agent_cleanup_reply(PhantomAgentCleanupState *, PhantomPair identity, uint64_t request,
                                     double now, double interval, bool valid, bool loading, uint8_t answer);
typedef struct { double idle; size_t slot; bool protected_page; } PhantomAgentPage;
size_t phantom_agent_awake(PhantomAgentPage *, size_t count, size_t limit, double busy);

// Pick 0 ignores, 1 enters mail, 2 cancels the held switch, 3 tries
// handoff before activation, 4 activates in this window.
uint8_t phantom_page_pick(bool mail, bool current, bool pending, bool asleep);

// Background media belongs to one window. Both returned buffers are
// borrowed until the next mutation. Order refers to the input source row.
typedef struct PhantomPlayerState PhantomPlayerState;
typedef struct { double delay, cover_wait, patience, handoff; } PhantomPlayerRules;
typedef struct { PhantomID id; double started, stopped; bool paused; } PhantomPlayerSource;
typedef struct {
    double duration;
    bool present, named, playing, live, loops, cover, visible, elsewhere;
} PhantomPlayerMedia;
typedef struct { PhantomID face; double now; bool showing, immediate; } PhantomPlayerStage;
typedef struct {
    const size_t *order;
    size_t count;
    double deadline; // Absolute media time, infinity when idle.
    bool clear;
} PhantomPlayerPlan;
PhantomPlayerRules phantom_player_rules(void);
PhantomPlayerState *phantom_player_new(void);
void phantom_player_free(PhantomPlayerState *);
void phantom_player_heard(PhantomPlayerState *, PhantomID, double now, bool playing, bool restart);
void phantom_player_promote(PhantomPlayerState *, PhantomID, bool playing);
const PhantomPlayerSource *phantom_player_sources(const PhantomPlayerState *, size_t *count);
PhantomPlayerPlan phantom_player_plan(PhantomPlayerState *, const PhantomPlayerMedia *, size_t count,
                                      PhantomPlayerStage);

// One crash history per window. Each settlement is a single native batch.
typedef struct PhantomPageEnds PhantomPageEnds;
typedef struct { PhantomID id; bool requested, again; } PhantomEndedPage;
PhantomPageEnds *phantom_page_ends_new(void);
void phantom_page_ends_free(PhantomPageEnds *);
void phantom_page_ends_settle(PhantomPageEnds *, PhantomEndedPage *, size_t count,
                              double now, double window, size_t limit);
typedef struct {
    bool chromium, requested, ending, outgrown, halting;
    bool settled, repeated, active, blank;
} PhantomTermination;
// 0 gather, 1 reload, 2 native crash screen, 3 memory stop,
// 4 user stop, 5 crash loop, 6 stale until selected.
uint8_t phantom_page_termination(PhantomTermination);
typedef struct {
    bool gone, webkit, stale, blank, pending, loading, failed, hollow, address, reported;
} PhantomRevival;
// 0 leave, 1 recover stale, 2 reopen hollow, 3 probe readiness,
// 4 recover in WebKit, 5 navigate the existing remote engine.
uint8_t phantom_page_revival(PhantomRevival);
typedef struct { double delay; size_t retry; bool window, poll, restore, open; } PhantomPageLoad;
PhantomPageLoad phantom_page_load(size_t tries, bool attached, bool wait_window, bool history, bool behind);

// Cross-window moves return 0 reject, 1 direct, 2 local, 3 shared pin.
typedef struct {
    bool automatic, blocked, normal, same_space, shared, private_tab, split, call, asleep, listed, terminal;
} PhantomWindowMove;
uint8_t phantom_window_move(PhantomWindowMove request);
// Candidates already share a key. Results 0 skip, 1 stop this window,
// 2 make a local copy, 3 make a shared pin.
typedef struct {
    bool shared, same_space, same_store, listed, call, asleep, built, private_tab, bench, guest, split, terminal;
} PhantomHandoffCandidate;
uint8_t phantom_handoff_match(bool automatic, bool pin, PhantomHandoffCandidate candidate);
// Slots are queried synchronously only until a match. Count means show
// the field. SIZE_MAX preserves selection.
typedef bool (*PhantomHandoffAvailable)(const void *, size_t);
size_t phantom_handoff_landing(size_t count, size_t departed, bool stand, bool active,
                               const void *context, PhantomHandoffAvailable available);
typedef struct {
    size_t count, replacement;
    bool normal, private_tab, selecting, replacing, front, blank, protected_tab;
} PhantomWindowArrival;
// Placement 0 deny, 1 append, 2 clear blank, 3 replace, 4 replace front.
uint8_t phantom_window_arrival(PhantomWindowArrival arrival);
// Focus 0 background, 1 restage, 2 select.
uint8_t phantom_window_focus(bool selecting, bool has_active, bool current);


typedef struct { double timeout; bool webkit, chromium, capture; } PhantomPageFrame;
PhantomPageFrame phantom_page_frame(bool early, bool deferred);
double phantom_spare_schedule(bool initial, bool fast, bool custom, double delay);
typedef struct { double retry; bool discard; } PhantomRenewal;
PhantomRenewal phantom_spare_renew(bool hidden, bool saving, bool reaching);
bool phantom_wake_related(bool borrow, bool extension_url, bool artifact,
                          const uint8_t *scheme, size_t length);

typedef struct {
    PhantomID id;
    size_t start, length;
    bool movable, shared, bench, requested, moving;
    size_t whole;
} PhantomDeparture;
typedef struct { size_t target; bool already_pinned; } PhantomMovePlan;
PhantomMovePlan phantom_departure(PhantomDeparture *, size_t count, const PhantomPair *, size_t npairs,
                                  const size_t *paths, size_t npaths, bool *going);
typedef struct { bool pin, kept, discard, active; } PhantomArrival;
typedef struct { size_t count; bool kept_active; } PhantomMerge;
PhantomMerge phantom_arrival(const PhantomArrival *, size_t count, size_t existing, bool top, size_t *);
typedef struct {
    PhantomID id, parent;
    size_t slot;
    bool eligible, available;
} PhantomSourceLink;
size_t phantom_source_links(PhantomSourceLink *links, size_t count,
                            const PhantomID *live, size_t live_count);
size_t phantom_core_after_close(const PhantomCore *, PhantomID leaving, const PhantomID *source,
                                bool consecutive, bool mail, size_t *slots, size_t capacity);

// Each terminal owns its stream. Bytes, parameters and print descriptors
// in the event are Rust-owned until the next call. Print and DCS events
// refer to the last length bytes consumed from the borrowed input.
typedef struct PhantomParser PhantomParser;
// A printable byte range with its ASCII prefix, optionally followed by
// one LF (ending = 1) or CR/LF (ending = 2). There is no input pointer.
typedef struct { size_t length, ascii; uint8_t ending; } PhantomPrintRun;
typedef enum {
    PhantomPending, PhantomPrint, PhantomExecute, PhantomEscape, PhantomControl,
    PhantomHook, PhantomData, PhantomUnhook, PhantomOsc, PhantomApc, PhantomInvalid
} PhantomParserAction;
typedef struct {
    PhantomParserAction action;
    uint8_t terminator;
    bool reset_before, reset_after;
    intptr_t code;
    const uint8_t *bytes;
    size_t length;
    const intptr_t *parameters;
    size_t count;
    uint64_t colons;
    const PhantomPrintRun *runs;
} PhantomParserEvent;
PhantomParser *phantom_parser_new(size_t max_osc);
void phantom_parser_free(PhantomParser *);
PhantomParserEvent phantom_parser_next(PhantomParser *, const uint8_t *, size_t size, size_t *position);
void phantom_parser_finish(PhantomParser *);

// SGR color kind 0 preserves the current value, 1 restores the default,
// 2 indexes the palette using r, and 3 supplies RGB channels.
typedef struct { uint8_t kind, r, g, b; } PhantomColor;
typedef struct {
    PhantomColor foreground, background, line;
    uint8_t style, underline;
} PhantomRendition;
PhantomRendition phantom_sgr(const intptr_t *, size_t count, uint64_t colons, uint8_t style, uint8_t underline);

typedef struct {
    intptr_t x, y, cols, rows, left, right, top, bottom;
    bool margins, origin;
} PhantomScreen;
typedef struct { intptr_t x, y; } PhantomPosition;
typedef bool (*PhantomWrapped)(void *, intptr_t);
// VT line operations. Rows and columns are zero based, bottom and right inclusive.
// Delta is positive downwards. A zero delta leaves the screen untouched.
typedef struct {
    intptr_t top, bottom, left, right, delta;
    bool columns, history, clear_pending;
} PhantomLineShift;
typedef struct { intptr_t y, carriage, return_x; bool scroll; } PhantomAdvance;
PhantomAdvance phantom_advance_line(PhantomScreen, bool reverse, bool returning);
PhantomLineShift phantom_line_shift(PhantomScreen, uint8_t command, intptr_t amount, bool history);
typedef struct {
    size_t head, count, capacity, base, display;
    bool history, reading, selecting, images;
} PhantomScrollState;
typedef struct {
    PhantomRing ring;
    size_t top, bottom, base, display, insert;
    // 0 invalid, 1 recycle, 2 append, 3 insert above footer, 4 rotate, 5 columns.
    uint8_t action;
    bool trimmed, advance, refresh;
} PhantomScrollPlan;
PhantomScrollPlan phantom_scroll(PhantomScreen, PhantomScrollState);
// Plain line feed with full-width margins, history and a following viewer.
// A zero count asks the caller to use the general path.
typedef struct { PhantomRing ring; size_t base; bool recycle; } PhantomScrollFeed;
typedef struct { uint64_t colons; uint16_t style; uint8_t semantic; } PhantomPen;
typedef struct { PhantomScrollFeed feed; size_t columns, writes; } PhantomTailRow;
typedef struct { size_t rows, bytes; PhantomPen pen; } PhantomOutput;
PhantomOutput phantom_output_plan(PhantomArena *, PhantomScrollState, size_t cols, size_t rows, PhantomPen,
                                  const intptr_t *params, size_t count, const uint8_t *input, size_t size,
                                  PhantomTailRow *, size_t capacity);
bool phantom_output_write(const PhantomArena *, const PhantomCells *, const PhantomTailRow *, size_t count);
size_t phantom_tail_plan(PhantomScrollState, size_t cols, size_t rows, const PhantomPrintRun *,
                         size_t count, PhantomTailRow *);
size_t phantom_tail_write(const PhantomCells *, const PhantomPrintRun *, size_t count,
                          const uint8_t *, size_t size, uint16_t style, uint8_t semantic);
PhantomScrollFeed phantom_scroll_feed(size_t head, size_t count, size_t capacity, size_t base,
                                      size_t y, size_t rows, size_t top, size_t bottom);
// Mark the payload IDs of the supplied rows into the existing 65536-bit set.
void phantom_mark_payloads(const PhantomCells *rows, size_t count, uint64_t *bits);
// Slots carry opaque reference values. Each input appears once on return.
bool phantom_rotate_lines(void **slots, size_t capacity, size_t head, size_t count,
                          size_t top, size_t bottom, intptr_t delta);
bool phantom_shift_columns(const PhantomCells *rows, size_t count, size_t left, size_t width,
                           intptr_t delta, uint64_t fill);
typedef struct {
    size_t start, end, changes;
    bool edge, wrap, mode, following, refresh;
} PhantomErased;
typedef struct { PhantomErased edit; size_t consumed, x; bool pending; PhantomPen pen; } PhantomRedraw;
PhantomRedraw phantom_redraw(PhantomCells, PhantomScreen, intptr_t row, uint8_t first,
                             intptr_t p, intptr_t q, uint64_t blank, const PhantomArena *, PhantomPen,
                             const uint8_t *suffix, size_t size);
typedef struct { PhantomCells page; PhantomErased edit; } PhantomEraseRow;
typedef struct {
    size_t first, end, x, y, cols, trim, base, shown;
    uint8_t mode;
    bool selective, reverse, detach;
} PhantomDisplay;
PhantomErased phantom_erase_line(PhantomCells, size_t cols, size_t x, uint8_t command, intptr_t parameter,
                                 bool iso, bool dec, uint64_t fill);
PhantomDisplay phantom_erase_plan(PhantomScreen, intptr_t parameter, bool iso, bool dec, size_t lines,
                                  size_t base, size_t shown);
bool phantom_erase_rows(PhantomDisplay, PhantomEraseRow *, size_t count, size_t first, uint64_t fill);
typedef struct { size_t top, left, height, width, target_y, target_x; bool reverse; } PhantomRectangle;
PhantomRectangle phantom_rectangle(PhantomScreen, intptr_t top, intptr_t left, intptr_t bottom, intptr_t right);
PhantomRectangle phantom_rectangle_copy(PhantomScreen, const intptr_t *, size_t count);
// SIZE_MAX changes requires native background color conversion for this row.
PhantomErased phantom_rectangle_clear(PhantomCells, size_t left, size_t width, bool iso);
PhantomPosition phantom_motion(PhantomScreen, uint8_t command, intptr_t p, intptr_t q);
typedef struct { size_t consumed; intptr_t x, y, first_dirty, last_dirty; } PhantomMotionRun;
PhantomMotionRun phantom_motion_run(PhantomScreen, uint8_t first, intptr_t p, intptr_t q,
                                    bool reverse_wrap, const uint8_t *suffix, size_t length);
PhantomPosition phantom_wrap_back(PhantomScreen, intptr_t count, bool pending, bool extended, void *, PhantomWrapped);
intptr_t phantom_tab_stop(const bool *flags, size_t size, intptr_t from, intptr_t edge, intptr_t count, bool forward);

// OSC 7501. Output holds id, app, title, message in order. A negative
// length denotes an absent optional string. State zero rejects the report.
typedef struct {
    size_t id;
    intptr_t app, title, message, progress;
    uint8_t state, kind;
} PhantomStatus;
PhantomStatus phantom_status(const uint8_t *, size_t size, uint8_t *output, size_t capacity);

// A terminal owns one index under SwiftTerm's terminal lock. Apply removals
// from back to front, append a replacement, then update inherited app names.
// The two slices expire at the next mutation or when the index is released.
typedef struct PhantomReports PhantomReports;
typedef struct { uint16_t row; int16_t provider; } PhantomAppBinding;
typedef struct {
    const uint16_t *removed; size_t removals;
    const PhantomAppBinding *bindings; size_t changes;
    intptr_t leader;
    bool accepted;
} PhantomReportEdit;
PhantomReports *phantom_reports_new(void);
intptr_t phantom_reports_find(const PhantomReports *, const uint8_t *id, size_t length);
void phantom_reports_free(PhantomReports *);
PhantomReportEdit phantom_reports_replace(PhantomReports *, const uint8_t *id, size_t length, uint8_t state, bool named);
PhantomReportEdit phantom_reports_clear(PhantomReports *, const uint8_t *id, size_t length, bool exiting);

// Strip controls, formatting and leading spinner symbols. For non-ASCII
// scalars the host provides its Unicode category: 1 hidden, 2 symbol, 0 other.
typedef uint8_t (*PhantomTitleClass)(uint32_t);
size_t phantom_clean_title(const uint8_t *input, size_t size, uint8_t *output, PhantomTitleClass);

// Extension coordination. Copy borrowed rows before callbacks. Event
// batches are detached from the index and require one release each.
typedef struct PhantomExtensionIndex PhantomExtensionIndex;
typedef struct { PhantomID window, tab; bool link; } PhantomClaim;
typedef struct {
    PhantomID tab, window, previous;
    size_t index, slot;
    uintptr_t properties;
    uint8_t kind; // 1 close, 2 open, 3 move, 4 activate, 5 change
    bool from, to;
} PhantomExtensionEvent;
typedef struct { const PhantomExtensionEvent *data; size_t count; bool row; } PhantomExtensionEvents;
PhantomExtensionIndex *phantom_ext_new(void);
void phantom_ext_free(PhantomExtensionIndex *);
void phantom_ext_release(PhantomExtensionEvents);
PhantomExtensionEvents phantom_ext_place(PhantomExtensionIndex *, const PhantomID *windows, size_t count,
                                          const PhantomClaim *, size_t claims);
void phantom_ext_close(PhantomExtensionIndex *, PhantomID window);
bool phantom_ext_home(const PhantomExtensionIndex *, PhantomID tab, PhantomID *window);
const PhantomID *phantom_ext_tabs(const PhantomExtensionIndex *, PhantomID window, size_t *count);
bool phantom_ext_row(PhantomExtensionIndex *, bool mark);
void phantom_ext_activate(PhantomExtensionIndex *, PhantomID window, PhantomID old, bool from, PhantomID next, bool to);
void phantom_ext_changed(PhantomExtensionIndex *, PhantomID tab, uintptr_t properties);
PhantomExtensionEvents phantom_ext_drain(PhantomExtensionIndex *, const PhantomID *windows, size_t count);

// Tab group listeners retain only numeric IDs. Delta arrays belong to
// the observer until its next diff or free. Copy before calling WebKit.
typedef struct PhantomExtGroups PhantomExtGroups;
typedef struct { PhantomID tab; intptr_t group; } PhantomGroupMember;
typedef struct { size_t slot; intptr_t group; } PhantomGroupChange;
// 0 created, 1 updated, 2 removed, 3 moved.
typedef struct { intptr_t group; uint8_t kind; } PhantomGroupEvent;
typedef struct {
    const PhantomGroupEvent *events; size_t count;
    const PhantomGroupChange *changes; size_t changed; bool notify;
} PhantomGroupDelta;
PhantomExtGroups *phantom_ext_groups_new(void);
void phantom_ext_groups_free(PhantomExtGroups *);
PhantomGroupDelta phantom_ext_groups_diff(PhantomExtGroups *, const PhantomGroupMember *, size_t count, size_t visible,
                                          const intptr_t *updated, size_t nupdated, intptr_t called);
size_t phantom_ext_group_order(const intptr_t *, size_t count, intptr_t *out);
size_t phantom_ext_group_moves(const intptr_t *, size_t old_count, const intptr_t *, size_t new_count, intptr_t *out);
size_t phantom_ext_regrouped(const PhantomGroupMember *, size_t old_count, const PhantomGroupMember *, size_t new_count,
                            PhantomGroupChange *out);
typedef struct { PhantomID folder; bool filed, pin, kept, member; } PhantomGroupSlot;
// 0 validate today, 1 move today with count writable order slots, 2 position
// among the kept. Returns -1 for a split folder or -2 for no members.
intptr_t phantom_ext_group_place(const PhantomGroupSlot *, size_t count, intptr_t index, uint8_t kind, size_t *order);

// One synchronized queue per browser window. Workers may only offer
// samples. Registration, retirement and delivery run on the main actor.
// The main actor owns the payloads, continuations and one deadline timer.
// Target zero denotes broadcast. Worker zero denotes a page.
typedef struct PhantomDelivery PhantomDelivery;
typedef struct { uint64_t seq; size_t slot; bool flush; } PhantomPublished;
typedef struct { uint64_t token, after, target; } PhantomQuestion;
typedef struct { uint64_t wake, deadline; size_t count; } PhantomReplies;
PhantomDelivery *phantom_delivery_new(size_t capacity);
void phantom_delivery_free(PhantomDelivery *);
PhantomPublished phantom_delivery_emit(PhantomDelivery *, uint64_t target);
PhantomQuestion phantom_delivery_poll(PhantomDelivery *, uint64_t now, uint64_t target, uint64_t worker,
                                      uint64_t after, bool has_after, bool naming);
uint64_t phantom_delivery_deadline(const PhantomDelivery *);
PhantomReplies phantom_delivery_tick(PhantomDelivery *, uint64_t now, bool listeners, PhantomQuestion *, size_t capacity);
size_t phantom_delivery_slots(const PhantomDelivery *, PhantomQuestion, size_t *, size_t capacity);
bool phantom_delivery_wake(PhantomDelivery *, uint64_t worker, uint64_t through);
void phantom_delivery_forget(PhantomDelivery *, uint64_t worker);

typedef struct PhantomDownloads PhantomDownloads;
typedef struct { uint64_t token; int64_t got, total; double fraction; bool known; } PhantomDownloadSample;
PhantomDownloads *phantom_downloads_new(void);
void phantom_downloads_free(PhantomDownloads *);
uint64_t phantom_downloads_start(const PhantomDownloads *);
void phantom_downloads_stop(const PhantomDownloads *, uint64_t token);
bool phantom_downloads_offer(const PhantomDownloads *, PhantomDownloadSample sample);
size_t phantom_downloads_drain(const PhantomDownloads *, bool timer, PhantomDownloadSample *, size_t capacity);

typedef struct PhantomDock PhantomDock;
typedef struct { int64_t got, total; } PhantomDownloadBytes;
PhantomDock *phantom_dock_new(void);
void phantom_dock_free(PhantomDock *);
double phantom_dock_report(PhantomDock *, uintptr_t key, const PhantomDownloadBytes *, size_t count);
