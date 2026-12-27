"""The components guide (docs/ui-components.md) against the inventory (web/components/components.js).

Here and not beside the inventory's own test: the UI test runner gets no docs/."""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def rows(guide):
    """(component ids, state) of each row of the "Which one to use" table."""
    for need, use, state in re.findall(r"^\|([^|\n]+)\|([^|\n]+)\|([^|\n]+)\|$", guide, re.M):
        ids = [i for i in re.findall(r"`([^`]+)`", use) if not i.startswith(".")]
        if ids:
            yield ids, state.strip()


def entries(inventory):
    """id -> True when the entry merges into another block; the chat's own parts are left out."""
    app = inventory.split("export const chatComponents")[0]
    parts = re.split(r"^    id: '([^']+)',$", app, flags=re.M)[1:]
    return {name: "mergesInto:" in body for name, body in zip(parts[::2], parts[1::2])}


class ComponentsGuideTests(unittest.TestCase):
    def setUp(self):
        self.rows = list(rows((ROOT / "docs/ui-components.md").read_text()))
        self.entries = entries((ROOT / "web/components/components.js").read_text())

    def test_the_guide_names_components_that_exist(self):
        self.assertGreater(len(self.entries), 40)
        self.assertGreater(len(self.rows), 8)
        for ids, _ in self.rows:
            for name in ids:
                self.assertIn(name, self.entries, "docs/ui-components.md names a component the inventory lacks")

    def test_a_standard_component_is_not_being_merged(self):
        standard = [name for ids, state in self.rows if state == "Standard" for name in ids]
        self.assertGreaterEqual(len(standard), 6)
        for name in standard:
            self.assertFalse(self.entries[name], f"{name} is Standard in the guide but merges into another block")


if __name__ == "__main__":
    unittest.main()
