import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import package_release as pr

PACK = {"name": "cabin-part1.zip", "size": 1, "sha256": "ab", "component": "cabin-full"}
AIRCRAFT = {"name": "a-part1.zip", "size": 1, "sha256": "cd", "component": "aircraft"}


class PacksFrom(unittest.TestCase):
    def test_a_release_that_builds_packs_is_their_own_source(self):
        self.assertEqual(pr.packs_from(None, "1.0.30", [AIRCRAFT, PACK]), "1.0.30")

    def test_a_full_release_without_packs_names_nothing(self):
        self.assertEqual(pr.packs_from(None, "1.0.30", [AIRCRAFT]), "")

    def test_a_patch_points_at_the_base_that_carries_them(self):
        base = {"version": "1.0.30", "files": [AIRCRAFT, PACK]}
        self.assertEqual(pr.packs_from(base, "1.0.31", [AIRCRAFT]), "1.0.30")

    def test_the_source_carries_forward_across_releases_that_rebuild_nothing(self):
        base = {"version": "1.0.31", "files": [AIRCRAFT], "packs_from": "1.0.30"}
        self.assertEqual(pr.packs_from(base, "1.0.32", [AIRCRAFT]), "1.0.30")

    def test_an_experimental_build_off_a_stable_base_takes_the_stable_packs(self):
        # The case that broke: 1.0.20-exp1 chained to 1.0.20 and served its
        # pre-fix interior packs; built on 1.0.30 it names 1.0.30 instead.
        base = {"version": "1.0.30", "files": [AIRCRAFT, PACK]}
        self.assertEqual(pr.packs_from(base, "1.0.30-exp1", [AIRCRAFT]), "1.0.30")

    def test_rebuilding_a_pack_overrides_an_inherited_source(self):
        base = {"version": "1.0.31", "files": [AIRCRAFT], "packs_from": "1.0.30"}
        self.assertEqual(pr.packs_from(base, "1.0.32", [AIRCRAFT, PACK]), "1.0.32")

    def test_every_pack_component_counts_as_one(self):
        for component in pr.PACK_COMPONENTS:
            self.assertTrue(pr.carries_packs([{"component": component}]), component)
        self.assertFalse(pr.carries_packs([AIRCRAFT, {"component": "converter"}]))


if __name__ == "__main__":
    unittest.main()
