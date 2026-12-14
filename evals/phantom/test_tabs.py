import unittest

from tabs import check_walk


class TabWalkTests(unittest.TestCase):
    def setUp(self):
        self.urls = ["active", "previous", "sleeping"]
        self.walk = {"open": True, "at": 1, "active": "active",
                     "tiles": [{"url": url} for url in self.urls]}

    def test_forward_and_reverse(self):
        check_walk(self.walk, self.urls, 1)
        check_walk(dict(self.walk, at=2), self.urls, -1)
        with self.assertRaises(ValueError):
            check_walk(self.walk, self.urls, -1)

    def test_reject_incomplete_duplicate_or_reordered_walk(self):
        tiles = self.walk["tiles"]
        for bad in (tiles[:2], tiles + tiles[:1], tiles[::-1]):
            with self.assertRaises(ValueError):
                check_walk(dict(self.walk, tiles=bad), self.urls, 1)
