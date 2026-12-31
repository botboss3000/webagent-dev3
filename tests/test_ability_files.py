"""Preflight validation of ability files (release.ability_file_problems): a mirror of the app's
loaders that refuses what the app would skip and accepts every shipped file."""
import importlib.util
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("ability_files_release", ROOT / "build-service/release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)
problems = release.ability_file_problems

TOOL = "abilities/Group/demo/tools/lookup/lookup.tool.json"
SKILL = "abilities/Group/demo/skills/extra.skill.md"
GOOD_SKILL = "---\nid: extra\ntitle: Extra\nwhen_to_use: When testing.\n---\nBody.\n"


def tool(**changes):
    body = {"name": "lookup", "description": "Look a thing up.", "effect": "read",
            "parameters": {"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"], "additionalProperties": False}}
    body.update(changes)
    return json.dumps(body).encode()


def rust_fields(source, struct):
    """Serialized field names of `pub struct <struct>` in Rust source (serde `rename` applied)."""
    body = re.search(r"pub struct " + struct + r" \{\n(.*?)\n\}", source, re.S).group(1)
    names, rename, skip = [], None, False
    for line in body.splitlines():
        found = re.search(r'rename = "([^"]+)"', line)
        if found:
            rename = found.group(1)
        skip = skip or "#[serde(skip)]" in line
        field = re.match(r"\s*pub (\w+):", line)
        if field:
            if not skip:
                names.append(rename or field.group(1))
            rename, skip = None, False
    return names


class AbilityFileTests(unittest.TestCase):
    def test_accepts_every_shipped_ability_file(self):
        abilities = ROOT / "abilities"
        checked, found = 0, []
        for file in sorted(abilities.rglob("*")):
            if file.is_file():
                path = file.relative_to(ROOT).as_posix()
                result = problems(path, file.read_bytes())
                found += result
                checked += path.endswith((".tool.json", ".skill.md", ".skill.json"))
        self.assertEqual(found, [])
        self.assertGreater(checked, 100)

    def test_tool_key_allowlist_matches_rust_struct(self):
        source = (ROOT / "crates/modules/abilities/src/tool_definitions.rs").read_text()
        moving = set(release.TOOL_KEYS_MOVING)
        rust = set(rust_fields(source, "ToolDefinition"))
        self.assertTrue(rust & moving)
        self.assertEqual(sorted(rust - moving), sorted(set(release.TOOL_KEYS) - moving))
        self.assertEqual(sorted(rust_fields(source, "ArgumentHints")), sorted(release.TOOL_HINT_KEYS))
        catalog = (ROOT / "crates/modules/abilities/src/catalog.rs").read_text()
        self.assertEqual(sorted(rust_fields(catalog.replace("struct SkillConfig {", "pub struct SkillConfig {").replace("    core:", "    pub core:").replace("    default_mode:", "    pub default_mode:"), "SkillConfig")), sorted(release.SKILL_CONFIG_KEYS))

    def test_effects_and_roles_match_rust(self):
        source = (ROOT / "crates/modules/abilities/src/tool_definitions.rs").read_text()
        effect = re.search(r"pub enum Effect \{(.*?)\}", source, re.S).group(1)
        self.assertEqual(tuple(name.lower() for name in re.findall(r"(\w+),", effect)), release.TOOL_EFFECTS)
        roles = re.search(r"pub const ROLES: \[&str; \d+\] = \[(.*?)\];", source, re.S).group(1)
        self.assertEqual(tuple(re.findall(r'"(\w+)"', roles)), release.TOOL_ROLES)

    def test_good_tool_passes(self):
        self.assertEqual(problems(TOOL, tool()), [])

    def test_hints_misplaced_key_named(self):
        found = problems(TOOL, tool(hints={"arguments": {"q": "text"}, "check": "x"}))
        self.assertEqual(found, [TOOL + ': key "hints.check" is not allowed (hints take only arguments and actions)'])

    def test_hints_must_name_real_arguments_and_action_values(self):
        params = {"type": "object", "properties": {"action": {"type": "string", "enum": ["get"]}, "q": {"type": "string"}},
                  "required": ["action"], "additionalProperties": False}
        self.assertEqual(problems(TOOL, tool(parameters=params, hints={"arguments": {"q": "x"}, "actions": {"get": "y"}})), [])
        self.assertEqual(problems(TOOL, tool(parameters=params, hints={"arguments": {"query": "x"}})),
                         [TOOL + ': key "hints.arguments.query" is not an argument in parameters.properties'])
        self.assertEqual(problems(TOOL, tool(parameters=params, hints={"actions": {"list": "y"}})),
                         [TOOL + ': key "hints.actions.list" is not a value of the action enum'])
        self.assertEqual(problems(TOOL, tool(parameters=params, hints={"arguments": {"q": " "}})),
                         [TOOL + ': key "hints.arguments.q" must be text of 1 to 1000 characters'])

    def test_unknown_effect_and_role_named(self):
        self.assertEqual(problems(TOOL, tool(effect="delete")), [TOOL + ': key "effect" must be read or write'])
        self.assertIn('key "default_policy.admin" names an unknown role',
                      problems(TOOL, tool(default_policy={"admin": "allow"}))[0])

    def test_unknown_top_level_key_named(self):
        self.assertIn('key "check" is not allowed', problems(TOOL, tool(check="x"))[0])

    def test_name_must_match_folder(self):
        self.assertEqual(problems(TOOL, tool(name="other")), [TOOL + ': key "name" must be "lookup" (the tool folder name)'])

    def test_required_not_in_properties(self):
        body = tool(parameters={"type": "object", "properties": {}, "required": ["q"], "additionalProperties": False})
        self.assertIn('names "q", which is not in parameters.properties', problems(TOOL, body)[0])

    def test_missing_effect_and_bad_json(self):
        body = json.loads(tool())
        del body["effect"]
        self.assertEqual(problems(TOOL, json.dumps(body).encode()), [TOOL + ': key "effect" is missing'])
        self.assertIn("JSON does not parse (line 1", problems(TOOL, b"{")[0])

    def test_skill_front_matter_each_fault(self):
        cases = {
            "# Title\n": "front matter missing: the file must start with a line containing only ---",
            "---\nid: extra\n": "front matter not closed: add a closing --- line",
            GOOD_SKILL.replace("id: extra", "id: other"): 'id: must be "extra" (the file name), found "other"',
            GOOD_SKILL.replace("title: Extra", "title:"): "title: missing or empty",
            GOOD_SKILL.replace("when_to_use: When testing.\n", ""): "when_to_use: missing or empty",
            GOOD_SKILL.replace("---\nBody", "default_mode: off\n---\nBody"): 'default_mode: must be loaded or on_request, found "off"',
            GOOD_SKILL.replace("Body.\n", "\n \n"): "body: empty after the front matter",
        }
        for text, message in cases.items():
            self.assertEqual(problems(SKILL, text.encode()), [SKILL + ": " + message], text)
        self.assertEqual(problems(SKILL, GOOD_SKILL.encode()), [])
        self.assertEqual(problems(SKILL, GOOD_SKILL.replace("\n", "\r\n").encode()), [])

    def test_skill_json_unknown_key(self):
        path = "abilities/Group/demo/skills/demo.skill.json"
        self.assertEqual(problems(path, b'{"core":true}'), [])
        self.assertEqual(problems(path, b'{"mode":"loaded"}'), [path + ': key "mode" is not allowed (allowed: core, default_mode)'])
        self.assertEqual(problems(path, b'{"default_mode":"sometimes"}'), [path + ': key "default_mode" must be loaded, on_request or off'])

    def test_bytes_that_are_not_utf8_are_a_problem_not_an_error(self):
        bad = b"\xff\xfe---"
        for path in ("abilities/Core/demo/skills/x.skill.md", "abilities/Core/demo/skills/demo.skill.json",
                     "abilities/Core/demo/tools/t/t.tool.json"):
            with self.subTest(path=path):
                found = release.ability_file_problems(path, bad)
                self.assertEqual(len(found), 1)
                self.assertTrue(found[0].startswith(path + ": "))

    def test_tool_skill_md_and_own_skill_need_no_front_matter(self):
        for path in ("abilities/Group/demo/tools/lookup/tool.skill.md", "abilities/Group/demo/tools/lookup.skill.md",
                     "abilities/Group/demo/skills/demo.skill.md", "abilities/Group/demo/demo.json"):
            self.assertEqual(problems(path, b"# no front matter\n"), [], path)


if __name__ == "__main__":
    unittest.main()
