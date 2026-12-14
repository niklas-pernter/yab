"""Exercise timing calculations without opening a browser."""
import unittest
from unittest.mock import patch

import workday


class NavigationTimingTests(unittest.TestCase):
    def measure(self, rows, urls=("one", "two")):
        tabs = [{"id": i, "url": url} for i, (url, _) in enumerate(rows)]
        with patch.object(workday, "ask", create=True,
                          side_effect=lambda request: {"value": rows[request["id"]][1]}):
            return workday.navigation_times(tabs, urls, 1000)

    def test_offsets_include_wait_before_each_navigation(self):
        # The second tab completes first. The benchmark must include the
        # delay before WebKit starts each navigation, regardless of order.
        times = self.measure([("one", ["one", 1020, 3, 6, 10, 84]),
                              ("blank", None), ("two", ["two", 1040, 3, 1, 10, 30])])
        self.assertEqual(times["loaded"], {"first": 70, "last": 104})
        self.assertEqual(times["interactive"], {"first": 30, "last": 50})

    def test_incomplete_or_unrelated_pages_fail_the_run(self):
        for row in (None, ["other", 1020, 3, 6, 10, 40], ["one", 900, 3, 6, 10, 40],
                    ["one", 1020, 3, 6, 10, 8], ["one", 1020, 3, 6, 10, 15001]):
            with self.subTest(row=row), self.assertRaises(RuntimeError):
                self.measure([("one", row)], ("one",))

    def test_a_duplicate_page_does_not_replace_a_missing_one(self):
        with self.assertRaises(RuntimeError):
            self.measure([("one", ["one", 1020, 3, 6, 10, 40])] * 2)


if __name__ == "__main__":
    unittest.main()
