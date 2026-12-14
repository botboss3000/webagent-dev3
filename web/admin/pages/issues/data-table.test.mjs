import test from 'node:test';
import assert from 'node:assert/strict';
import {viewRows, cellText} from './data-table.js';

const columns = [{key: 'id', label: '#', sortValue: (row) => row.id}, {key: 'title', label: 'Title'}, {key: 'status', label: 'Status'}];
const rows = [{id: 10, title: 'Paging', status: 'open'}, {id: 2, title: 'Crash', status: 'resolved'}, {id: 3, title: 'Slow read', status: 'open'}];
const base = {query: '', excluded: {}, hidden: [], sort: null};

test('value filters drop excluded values and search matches shown columns only', () => {
  assert.deepEqual(viewRows(rows, columns, {...base, excluded: {status: ['resolved']}}).map((r) => r.id), [10, 3]);
  assert.deepEqual(viewRows(rows, columns, {...base, query: 'slow'}).map((r) => r.id), [3]);
  assert.deepEqual(viewRows(rows, columns, {...base, query: 'slow', hidden: ['title']}), []);
});

test('sorting uses the numeric sort value and both directions', () => {
  assert.deepEqual(viewRows(rows, columns, {...base, sort: {key: 'id', dir: 'asc'}}).map((r) => r.id), [2, 3, 10]);
  assert.deepEqual(viewRows(rows, columns, {...base, sort: {key: 'title', dir: 'desc'}}).map((r) => r.title), ['Slow read', 'Paging', 'Crash']);
});

test('a missing value reads as blank', () => {
  assert.equal(cellText({key: 'x'}, {}), '');
});
