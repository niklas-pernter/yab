import unittest

from render import summarize, trace_switch


class RevealTests(unittest.TestCase):
    def setUp(self):
        self.trace = [{"e": "input", "what": "select", "t": 1},
                      {"e": "show", "owner": "abc", "still": True, "t": 1.006},
                      {"e": "still", "owner": "abc", "t": 1.007},
                      {"e": "reveal", "painted": True, "ms": 19, "t": 1.026}]

    def test_still_is_not_a_live_reveal(self):
        self.assertEqual(trace_switch(self.trace, "abc"),
                         {"show_ms": 6, "cover_ms": 7, "reveal_ms": 26, "wait_ms": 19, "still": True})

    def test_missing_duplicate_or_unpainted_reveal_is_never_fast(self):
        for trace in (self.trace[:-1], self.trace + [self.trace[-1]],
                      self.trace[:-1] + [dict(self.trace[-1], painted=False)]):
            with self.assertRaises(ValueError):
                trace_switch(trace, "abc")

    def test_wrong_owner_and_reordered_events_fail(self):
        with self.assertRaises(ValueError):
            trace_switch(self.trace, "xyz")
        self.trace[1]["t"] = 2
        with self.assertRaises(ValueError):
            trace_switch(self.trace, "abc")

    def test_cold_switch_waits_for_live_paint(self):
        trace = [self.trace[0], dict(self.trace[1], still=False), self.trace[-1]]
        self.assertEqual(trace_switch(trace, "abc")["cover_ms"], 26)

    def test_missing_late_and_wrong_tab_previews_fail(self):
        for layers in ([], [self.trace[2]] * 2, [dict(self.trace[2], t=1.04)],
                       [dict(self.trace[2], owner="xyz")]):
            with self.assertRaises(ValueError):
                trace_switch(self.trace[:2] + layers + self.trace[-1:], "abc")

    def test_long_tail_stays_visible(self):
        samples = [dict(show_ms=i, cover_ms=i, wait_ms=i, reveal_ms=i, still=False) for i in range(1, 21)]
        self.assertEqual(summarize(samples)["reveal_ms"], {"median": 10.5, "p95": 19, "max": 20})
