#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// All buffers belong to Swift for the duration of a synchronous call.
// Slots refer to positions before sorting. No tab or page pointers cross.
typedef struct { uint8_t bytes[16]; } PhantomID;
typedef struct { PhantomID first, second; } PhantomPair;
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

size_t phantom_idle(PhantomSleeper *tabs, size_t count, double wait);
size_t phantom_relief(const PhantomSleeper *eligible, size_t count);

typedef struct {
    double used;
    size_t bytes, slot;
    bool reduced, near, showing;
    bool halve, drop;
} PhantomPreview;

void phantom_previews(PhantomPreview *frames, size_t count, size_t budget, size_t whole);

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
typedef struct { size_t order, more; bool kept, shown, listed; } PhantomMember;
size_t phantom_folder(PhantomMember *row, size_t count, size_t limit, bool open, bool sealed, bool carried, bool folding);
typedef struct { PhantomPair pair; double share; size_t slot; } PhantomSplit;
size_t phantom_restore(PhantomSplit *pairs, size_t count, double least, double most);

typedef struct { size_t start, length, first; bool eligible; } PhantomKey;
void phantom_groups(const uint8_t *bytes, size_t size, PhantomKey *keys, size_t count);
typedef struct { size_t start, length; bool badfilter, skip; } PhantomLine;
size_t phantom_filters(const uint8_t *bytes, size_t size, PhantomLine *lines, size_t capacity, size_t *cursor);

typedef struct { double last; int64_t received, total; bool started; } PhantomMeter;
bool phantom_progress(PhantomMeter *meter, double now, double interval, int64_t received, int64_t total);
size_t phantom_crashes(double *times, size_t count, double now, double window, size_t limit);
typedef struct { double time, cpu; } PhantomSample;
bool phantom_overloaded(const PhantomSample *samples, size_t count, double window, double share, size_t *discard);
