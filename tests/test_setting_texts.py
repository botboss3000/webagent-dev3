"""The texts an ability shows people stay short: docs/drop-in-abilities.md, "Texts people read"."""
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
MOST_SENTENCES, MOST_CHARACTERS, MOST_LABEL = 2, 200, 30


def too_long(text):
    return len(text) > MOST_CHARACTERS or len(re.findall(r"[.!?](?:\s|$)", text)) > MOST_SENTENCES


def manifests():
    for path in sorted((ROOT / "abilities").glob("*/*/*.json")):
        if path.stem == path.parent.name:
            yield path, json.loads(path.read_text(encoding="utf-8"))


class SettingTexts(unittest.TestCase):
    def test_hints_notes_and_choices_are_short(self):
        wrong = []
        for path, manifest in manifests():
            name = path.parent.name
            if too_long(manifest.get("migration_note") or ""):
                wrong.append(f"{name}: migration_note")
            # With a skill, the agent searches the description (list_skills).
            if not any(path.parent.rglob("*.skill.md")) and too_long(manifest.get("description") or ""):
                wrong.append(f"{name}: description")
            config = manifest.get("config")
            for setting in (config.get("settings") or []) if isinstance(config, dict) else []:
                if too_long(setting.get("hint") or ""):
                    wrong.append(f"{name}: {setting['key']} hint")
                wrong += [f"{name}: {setting['key']} choice {option['label']!r}" for option in setting.get("options") or []
                          if len(option.get("label") or "") > MOST_LABEL]
        self.assertEqual(wrong, [])


if __name__ == "__main__":
    unittest.main()
