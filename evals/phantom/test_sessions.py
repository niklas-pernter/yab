import copy
import unittest

from sessions import check_disk, fixture


class SessionProbeTests(unittest.TestCase):
    def setUp(self):
        self.row = fixture(12345)
        self.saved = copy.deepcopy(self.row)
        self.saved["active"] = 450

    def test_saved_position_and_folder_ids(self):
        check_disk(self.saved, self.row)
        for modify in [lambda r: r.update(active=510), lambda r: r.update(nothingInFront=True),
                       lambda r: r["tabs"].reverse(), lambda r: r["tabs"].pop(),
                       lambda r: r["tabs"][5].update(folder="wrong"),
                       lambda r: r["tabs"][2]["folderPath"][0].update(id="wrong"),
                       lambda r: r["pairs"][0].update(share=0.6)]:
            changed = copy.deepcopy(self.saved)
            modify(changed)
            with self.assertRaises(RuntimeError):
                check_disk(changed, self.row)
