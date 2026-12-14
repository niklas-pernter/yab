import unittest

from speedometer import check_score


class BrowserBenchScoreTests(unittest.TestCase):
    def setUp(self):
        self.final = dict(version="3.1", valid=True, score="51.1", uncertainty="± 1.7",
                          focused=True, hidden=False)

    def test_rejects_invalid_scores_and_different_versions(self):
        for change in (dict(valid=False), dict(version="3.0"), dict(score="NaN"),
                       dict(score="Infinity"), dict(score="0"), dict(score="")):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                check_score(dict(self.final, **change), [self.final], 0)

    def test_regaining_focus_does_not_erase_interruption(self):
        result = check_score(self.final, [self.final, dict(focused=False, hidden=True), self.final], 1)
        self.assertEqual(result["samples"], 3)
        self.assertEqual(result["hidden_samples"], 1)
        self.assertEqual(result["unfocused_samples"], 1)
        self.assertEqual(result["inactive_window_samples"], 1)
        self.assertEqual(result["uncertainty"], "± 1.7")
