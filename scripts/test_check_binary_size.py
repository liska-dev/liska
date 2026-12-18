import unittest

from scripts.check_binary_size import LIMITS, check


class BinarySizeTest(unittest.TestCase):
    def test_each_binary_is_held_to_its_own_limit(self):
        for name, limit in LIMITS.items():
            self.assertTrue(check(name, int(limit)), name)
            self.assertFalse(check(name, int(limit) + 1), name)


if __name__ == "__main__":
    unittest.main()
