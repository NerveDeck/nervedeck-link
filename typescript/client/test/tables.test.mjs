import { test } from 'node:test';
import assert from 'node:assert/strict';
import { COMMANDS, EVENTS, PROTOCOL } from '../src/generated/tables.ts';
import { createApi } from '../src/api.ts';

test('every command of the table has an api function and nothing else is called', () => {
  const called = new Set();
  const api = createApi(async (name) => { called.add(name); });
  for (const fn of Object.values(api)) fn('x', 'y', 'z');
  assert.deepEqual([...called].sort(), COMMANDS.map((c) => c.name).sort());
  // The client asks the host for nothing: no `get_*` / `*_status` / `*_info` reads (set_device_info tells).
  assert.deepEqual([...called].filter((n) => /^get_|_status$|^power_info$/.test(n)), []);
});

test('the table is protocol 1 and knows the events outside the shared bus', () => {
  assert.equal(PROTOCOL, 1);
  const direct = EVENTS.filter((e) => !e.bus).map((e) => e.name).sort();
  assert.deepEqual(direct, ['control-error', 'control-status', 'deck-tiles', 'deck-view', 'heartbeat', 'host-info', 'pad-rumble', 'permissions', 'power-info', 'theme']);
});
