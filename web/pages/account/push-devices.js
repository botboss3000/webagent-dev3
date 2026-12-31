'use strict';
// Notifications on your devices (Manage account; docs/push-notifications-implementation.md, "In the browser"):
// turn notifications on or off for this browser, send it a test, and remove the person's other
// devices. Hidden while the setting leaves this person out (GET /push: `available: false`); a
// guest sees only that an account gets notifications, while every member does. The browser part (permission, service worker,
// subscription, what this browser remembers) is web/push/device.js. The seven switches belong to
// the device: what it is told about. Someone who gets only the help requests of the agents they
// work for (GET /push: `staff_only: true`) has no switches.
import { brand } from '../../shared-assets/brand/brand.js';
import { createConfigList, createToggleRow } from '../../components/config-rows/config-rows.js';
import * as push from '../../push/device.js';
import { newestEntry, noteCaused } from '../../push/caused.js';
import { actions, button as plainButton, heading, help, item, node, rows, status as statusLine } from '../shared/account-parts.js';

const INTRO = 'Get a notification when a chat needs you, a long run ends or the team writes to you. It shows the title and the first line, '
  + 'also on a locked screen, so turn it on only on a device of your own.';
const STAFF_ONLY = 'You get a notification when someone in one of your agents\u2019 chats asks for a person.';
const KEEPS = `It keeps working after your sign-in runs out, until someone opens ${brand.name} here without signing in as you.`;
const SENT = 'You should have just received a notification. If not, allow notifications for this browser in your '
  + 'phone\u2019s or computer\u2019s settings.';
const AGAIN = 'Notifications are on again for this device.';
const TESTED = 'Test notification sent.';
const STOPPED = 'Notifications stopped on this device.';
const FAILED = 'The last notification could not be delivered.';
const ELSEWHERE = `Stopped. Open ${brand.name} there to start again.`;
const HOME_SCREEN = `On iPhone and iPad, first add ${brand.name} to the Home Screen: tap Share, then Add to Home Screen. `
  + 'Open it from there and turn notifications on.';
const UNSUPPORTED = 'This browser cannot show notifications.';
const DENIED = 'Your browser blocks notifications from this site. Allow them in the browser\u2019s site settings, then '
  + 'reload this page.';
const DENIED_APP = `Open the iPhone\u2019s Settings, then Notifications, then ${brand.name}, and allow notifications.`;
// What this browser's refusals mean, by the code web/push/device.js gives them.
const BROWSER = {
  unanswered: 'Look for a bell in the address bar and choose Allow, then tap Turn on again.',
  worker: 'This browser could not start notifications. Reload the page and try again.',
};
const GUEST = 'Create an account to get notifications on your devices.';
const DAY = 24 * 60 * 60;

/** "Finished, for runs over 1 minute" for the configured length. */
function finishedTitle(seconds) {
  const s = Number(seconds) || 60;
  const length = s % 60 === 0
    ? (s === 60 ? '1 minute' : (s / 60) + ' minutes')
    : s + ' seconds';
  return 'Finished, for runs over ' + length;
}

/** The device's switches, in the section's order. */
const SWITCHES = [
  ['needs_you', () => 'Needs your approval or an answer'],
  ['stopped', () => 'Failed or stopped'],
  ['resumed', () => 'Continued by itself after a limit or missing credit'],
  ['finished', (server) => finishedTitle(server.finished_after_seconds)],
  ['scheduled', () => 'Reminders and scheduled tasks'],
  ['model_problem', () => 'Model problem'],
  ['messages', (server, me) => (me.is_admin ? 'Messages from users and the team' : 'Messages from the team')],
];

const date = (seconds) => new Date(seconds * 1000).toLocaleDateString([], { day: 'numeric', month: 'long' });

/** "today", "yesterday" or the date, for when a device was last opened. */
function lastOpened(seconds) {
  const midnight = new Date().setHours(0, 0, 0, 0) / 1000;
  if (seconds >= midnight) return 'today';
  if (seconds >= midnight - DAY) return 'yesterday';
  return date(seconds);
}

/** Why notifications cannot be turned on in this browser, or '' when they can. */
function blocked() {
  if (!push.supported()) return push.apple() && !push.installed() ? HOME_SCREEN : UNSUPPORTED;
  if (Notification.permission === 'denied') return push.apple() && push.installed() ? DENIED_APP : DENIED;
  return '';
}

/** The text for a failed action: this browser's refusal in plain words, or the server's own text. */
function explain(error) {
  if (error?.code === 'denied') return push.apple() && push.installed() ? DENIED_APP : DENIED;
  return BROWSER[error?.code] || error?.message || 'Something went wrong. Try again.';
}

export function mountPushDevices(host, request, me) {
  let disposed = false, generation = 0;
  // What the last action said; kept across the reload that follows it.
  let said = '';
  // The device this browser turned on while the page was open: {id, again}.
  let turnedOn = null;
  // The newest Notifications page entry before turning on (web/push/caused.js).
  let before = null;
  const status = statusLine();

  /** A button that runs `action` from its tap: nothing is awaited before it, so turning on asks
   *  for permission inside the tap, as browsers require. `action` resolves the text to show. */
  const button = (label, primary, action) => {
    const b = plainButton(label, primary ? 'primary' : '', () => {
      b.disabled = true;
      said = '';
      status.textContent = '';
      let done;
      try { done = Promise.resolve(action()); } catch (error) { done = Promise.reject(error); }
      void done.then((text) => { said = text || ''; }, (error) => { said = explain(error); })
        .then(() => { if (!disposed) return load(); });
    });
    return b;
  };

  async function turnOn(server) {
    const turned = await push.turnOn(me, server, request);
    turnedOn = turned;
    if (!turned.again && before !== null) void noteCaused(me, request, before);
    return '';
  }

  /** This browser: on, stopped, blocked, or ready to be turned on. */
  function thisDevice(server, here, subscribed) {
    const why = blocked();
    if (why) return [help(why)];
    if (here?.on && subscribed && Notification.permission === 'granted') {
      const parts = [heading('This device')];
      if (turnedOn?.id === here.id) parts.push(help(turnedOn.again ? AGAIN : SENT));
      if (here.last_result) parts.push(node('p', FAILED, 'account-help'));
      const path = '/push/devices/' + encodeURIComponent(here.id);
      if (!server.staff_only) parts.push(switchList(server, here, path));
      parts.push(actions(
        button('Send a test', false, () => request(path, 'PATCH', { test: true }).then(() => TESTED)),
        button('Turn off', false, () => push.turnOff(me, here.id, request).then(() => { turnedOn = null; return ''; }))));
      return parts;
    }
    // Turned on here before (remembered), but stopped since: by the server, by the browser
    // dropping its subscription, or by a removal on another device.
    if (push.remembered(me)) {
      return [help(STOPPED), actions(button('Turn on again', true, () => turnOn(server)))];
    }
    return [actions(button('Turn on for this device', true, () => turnOn(server)))];
  }

  /** The seven switches of this device; each change saves all of them. */
  function switchList(server, here, path) {
    const box = node('div');
    const list = createConfigList(box, { label: 'What this device is told about', plain: true });
    const current = {};
    for (const [key] of SWITCHES) current[key] = here.switches?.[key] !== false;
    for (const [key, title] of SWITCHES) {
      createToggleRow(list, {
        title: title(server, me), value: current[key], hover: false,
        onSave: async (value) => {
          const next = { ...current, [key]: value };
          await request(path, 'PATCH', { switches: next });
          current[key] = value;
        },
      });
    }
    return box;
  }

  function otherDevices(devices) {
    if (!devices.length) return [];
    const list = rows();
    for (const device of devices) {
      const detail = device.on
        ? 'Turned on ' + date(device.created_at) + ' \u00b7 last opened ' + lastOpened(device.opened_at)
          + (device.last_result ? ' \u00b7 the last notification could not be delivered' : '')
        : ELSEWHERE;
      const path = '/push/devices/' + encodeURIComponent(device.id);
      item(list, device.name || 'A browser', detail, [['Remove', async () => { await request(path, 'DELETE'); said = ''; await load(); }]]);
    }
    return [heading('Your other devices'), list];
  }

  async function load() {
    const current = ++generation;
    let answer;
    try {
      answer = await request('/push');
    } catch (error) {
      if (disposed || current !== generation) return;
      // Refused (not a person's own sign-in): there is nothing to show here.
      if (error.status === 403) { host.hidden = true; return; }
      host.hidden = false;
      host.replaceChildren(help(error.message));
      return;
    }
    if (disposed || current !== generation) return;
    // A guest is told only while every account gets notifications.
    if (!answer.available && answer.account) {
      host.hidden = false;
      host.replaceChildren(help(GUEST));
      return;
    }
    if (!answer.available) { host.hidden = true; host.replaceChildren(); return; }
    const devices = answer.devices || [];
    const entry = push.remembered(me);
    const here = entry ? devices.find((device) => device.id === entry.device) : null;
    const subscribed = await push.subscribed();
    if (disposed || current !== generation) return;
    if (!here?.on && before === null) before = await newestEntry(request);
    if (disposed || current !== generation) return;
    status.textContent = said;
    host.hidden = false;
    host.replaceChildren(
      help(answer.staff_only ? STAFF_ONLY : INTRO),
      ...thisDevice(answer, here, subscribed),
      ...otherDevices(devices.filter((device) => device.id !== here?.id)),
      status, help(KEEPS));
  }
  void load();
  return () => { disposed = true; generation++; host.replaceChildren(); };
}
