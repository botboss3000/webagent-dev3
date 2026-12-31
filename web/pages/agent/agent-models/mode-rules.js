'use strict';
// A chat mode's editable fields (agent identity `execution_modes`) and the words for them, shared by
// the chat modes on Modes and Models and the instructions on Abilities. No imports, so node tests
// can load it. Limits match crates/modules/agents/src/modes.rs.

// `told`: the field is text the agent is told, so Abilities lists it with the instructions.
export const MODE_FIELDS = [
  {key: 'label', title: 'Name', word: 'name', maxLength: 40},
  {key: 'description', title: 'Description', word: 'description', maxLength: 240, hint: 'Shown with the mode in the chat’s mode menu.'},
  {key: 'prompt', title: 'Instructions', word: 'instructions', maxLength: 30000, long: true, told: true, hint: 'What the agent is told about working in this mode.'},
  {key: 'turn_label', title: 'Per-turn label', word: 'per-turn label', maxLength: 60, told: true, hint: 'The heading above the per-turn guidance.'},
  {key: 'turn_guidance', title: 'Per-turn guidance', word: 'per-turn guidance', maxLength: 4000, long: true, told: true,
    hint: 'Sent with every turn in this mode, after the per-turn label. Leave both empty to send nothing.',
    tip: 'The per-turn label and this text are sent to the model with every turn while the session is in this mode, after the conversation history, and never saved in it. Use it for guidance the agent must follow on every turn, on top of the mode. Through a bridge (Claude Code, OpenCode), they are added with each user message, and again at the next step when they change.'},
];

export const modeTitle = (mode) => mode.label.trim() || 'Unnamed mode';
export const modeChange = (mode, word) => modeTitle(mode) + ' mode: ' + word + ' changed';
// What a page edits: each mode's own fields, without what the server adds to them.
export const modesOf = (identity) => (identity?.execution_modes || []).map(({permission_policy, ...mode}) => structuredClone(mode));
