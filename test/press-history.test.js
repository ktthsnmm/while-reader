import assert from 'node:assert/strict';
import { test } from 'node:test';

import { createPressHistory, createResetUndo } from '../src/renderer/manager/press-history.js';

test('reset undo works when the slider was not touched afterwards', () => {
  const u = createResetUndo();
  let value = 50;
  const undo = u.offer(() => (value = 30));
  undo();
  assert.equal(value, 30);
  value = 50;
  undo(); // a second click does nothing
  assert.equal(value, 50);
});

test('dragging after a reset makes the pending undo do nothing', () => {
  const u = createResetUndo();
  let value = 50;
  const undo = u.offer(() => (value = 30));
  value = 80; // user drags
  u.invalidate();
  undo();
  assert.equal(value, 80);
});

test('a newer reset replaces the older undo', () => {
  const u = createResetUndo();
  let value = 50;
  const older = u.offer(() => (value = 30));
  const newer = u.offer(() => (value = 70));
  older();
  assert.equal(value, 50);
  newer();
  assert.equal(value, 70);
});

test('plain double-click: undo returns the value before the first press', () => {
  const p = createPressHistory();
  p.press(1, 30); // first press moves thumb to 70
  p.press(2, 70);
  assert.equal(p.beforeDoubleClick(70), 30);
});

test('slow system double-click speed: no hard-coded interval, trusts the click count', () => {
  const p = createPressHistory();
  p.press(1, 30);
  // second press arrives late (e.g. 900ms) but the system still counts it as click 2
  p.press(2, 70);
  assert.equal(p.beforeDoubleClick(70), 30);
});

test('single click or drag, then a separate double-click: undo goes to the value just before the double-click', () => {
  const p = createPressHistory();
  p.press(1, 10); // single click / drag: 10 -> 40
  p.press(1, 40); // system says new sequence: double-click starts here
  p.press(2, 55);
  assert.equal(p.beforeDoubleClick(55), 40);
});

test('click counted into the same sequence: the double-click is the last two presses', () => {
  const p = createPressHistory();
  p.press(1, 10);
  p.press(2, 40);
  p.press(3, 55);
  assert.equal(p.beforeDoubleClick(55), 40);
});

test('no recorded presses falls back to the current value', () => {
  const p = createPressHistory();
  assert.equal(p.beforeDoubleClick(42), 42);
  p.press(0, 12); // synthetic events without detail start a new sequence
  assert.equal(p.beforeDoubleClick(42), 12);
});
