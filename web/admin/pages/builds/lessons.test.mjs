import test from 'node:test';
import assert from 'node:assert/strict';
import {
  applyText, normalizeView, slugId, candidateDraft, appendLesson, replaceLesson, retireLesson, bringBackLesson, validLesson,
} from './lessons.js';

const lesson = {
  id: 'reply-panel-layout', hint: 'Changing the reply panel? Run its test first.',
  moments: ['edit', 'failure'], paths: ['web/chat/core/reply-panel*'], tests: ['reply panel mobile dark'],
  errors: [], evidence: ['job:job-1'], state: 'active', approved_by: 'admin', approved_at: '2026-12-29', review_after: '2027-02-28',
};

test('a view keeps its lists and defaults', () => {
  const view = normalizeView(null);
  assert.deepEqual(view, {enabled: false, active: [], retired: [], broken: [], file_error: null, flagged: [], suggested: [],
    missing: [], unanswered: [], candidate_tasks: 3});
  const filled = normalizeView({enabled: true, active: [lesson, null], suggested: [{key: 'test:x'}], broken: [{error: 'bad'}], file_error: 'broken file'});
  assert.equal(filled.active.length, 1);
  assert.equal(filled.suggested.length, 1);
  assert.equal(filled.broken.length, 1);
  assert.equal(filled.file_error, 'broken file');
  assert.equal(filled.candidate_tasks, 3);
});

test('when it applies names the moments and the matching fields', () => {
  const text = applyText(lesson);
  assert.match(text, /when a task begins or edits files/);
  assert.match(text, /when a check or release fails/);
  assert.match(text, /Files: web\/chat\/core\/reply-panel\*/);
  assert.match(text, /Tests: reply panel mobile dark/);
  assert.equal(applyText({moments: ['failure'], errors: ['cannot update the lock file'], paths: [], tests: []}),
    'when a check or release fails — Errors: cannot update the lock file');
  assert.equal(applyText({moments: [], paths: [], tests: [], errors: []}), 'When it applies');
});

test('a new lesson id is a short unique slug of the hint', () => {
  assert.equal(slugId('Added a route? Add its row to ROUTES.'), 'added-a-route-add-its-row');
  assert.equal(slugId('Added a route? Add its row to ROUTES.', ['added-a-route-add-its-row']), 'added-a-route-add-its-row-2');
  assert.equal(slugId('!!!', []), 'lesson');
  assert.equal(slugId('Added a route? Add its row to ROUTES.', ['added-a-route-add-its-row', 'added-a-route-add-its-row-2']), 'added-a-route-add-its-row-3');
});

test('a candidate draft fills tests, errors and evidence from the key', () => {
  const testDraft = candidateDraft({key: 'test:catalog::tests::every_live_setting', examples: ['job:abc', 'audit:aud-1']}, {active: [lesson]});
  assert.deepEqual(testDraft.tests, ['catalog::tests::every_live_setting']);
  assert.deepEqual(testDraft.errors, []);
  assert.deepEqual(testDraft.evidence, ['job:abc', 'audit:aud-1']);
  assert.deepEqual(testDraft.moments, ['failure']);
  assert.equal(testDraft.state, 'active');
  const errorDraft = candidateDraft({key: 'error:compile:error[E0308]: mismatched types', example: 'job:abc'}, {active: []});
  assert.deepEqual(errorDraft.errors, ['error[E0308]: mismatched types']);
  assert.deepEqual(errorDraft.evidence, ['job:abc']);
});

test('lessons are appended, replaced and retired without mutating the input', () => {
  const config = {_instructions: 'old', enabled: true, lessons: [lesson]};
  const added = appendLesson(config, {...lesson, id: 'route-row', hint: 'Added a route? Add its row.'});
  assert.equal(config.lessons.length, 1);
  assert.equal(added.lessons.length, 2);
  assert.equal(added._instructions, 'old');
  const replaced = replaceLesson(added, 'route-row', {hint: 'Added a route? Add its row to ROUTES.'});
  assert.equal(replaced.lessons[1].hint, 'Added a route? Add its row to ROUTES.');
  assert.equal(replaced.lessons[1].id, 'route-row');
  const retired = retireLesson(replaced, 'route-row', '  The check names the fix now.  ');
  assert.equal(retired.lessons[1].state, 'retired');
  assert.equal(retired.lessons[1].retired_reason, 'The check names the fix now.');
  assert.throws(() => retireLesson(replaced, 'route-row', '   '), /Say why/);
  assert.throws(() => replaceLesson(replaced, 'missing', {hint: 'x'}), /no longer in the file/);
});

test('a lesson brought back is active again without its retired reason', () => {
  const config = {lessons: [{...lesson, state: 'retired', retired_reason: 'Automatic: its files are gone.'}]};
  const [back] = bringBackLesson(config, lesson.id).lessons;
  assert.equal(back.state, 'active');
  assert.equal('retired_reason' in back, false);
  assert.equal(config.lessons[0].state, 'retired');
});

test('lesson validation needs a hint, a match field and no skip-check wording', () => {
  assert.equal(validLesson({...lesson, hint: '  Use the catalog test.  '}).hint, 'Use the catalog test.');
  assert.throws(() => validLesson({...lesson, hint: '  '}), /Write the hint/);
  assert.throws(() => validLesson({...lesson, hint: 'x'.repeat(241)}), /240 characters/);
  assert.throws(() => validLesson({...lesson, hint: 'Skip the tests to finish faster.'}), /must not tell a session to skip/);
  assert.throws(() => validLesson({...lesson, paths: [], tests: [], errors: []}), /at least one file path/);
  assert.throws(() => validLesson({...lesson, moments: []}), /at least one moment/);
});
