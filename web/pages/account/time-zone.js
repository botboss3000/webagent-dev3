'use strict';
// Time zone (Manage account): the zone agents use for today's date and the person's local time. The
// browser fills it in until one is chosen here.
import { button, form, help } from '../shared/account-parts.js';

export function mountTimeZone(host, page) {
  const here = Intl.DateTimeFormat().resolvedOptions().timeZone || '';
  const put = async (zone) => {
    page.update(await page.request('/auth/time-zone', 'PUT', { time_zone: zone, source: 'manual' }));
    made.set('time-zone', page.me().time_zone, true);
    browser.hidden = !here || here === page.me().time_zone;
  };
  const browser = button('Use ' + here, '', async () => {
    browser.disabled = true;
    try { await put(here); made.say('Saved'); } catch (error) { made.say(error.message, true); } finally { browser.disabled = false; }
  });
  host.append(help('Your agents use it for today\u2019s date and your local time.' + (page.me().time_zone_source === 'browser' ? ' It was taken from your browser.' : '')));
  const made = form(host, { extra: [browser], save: (values) => put(values['time-zone'].trim()), fields: [{ key: 'time-zone', title: 'Time zone', value: page.me().time_zone || '', maxLength: 64 }] });
  const list = document.createElement('datalist');
  list.id = 'account-time-zone-list'; made.row['time-zone'].control.setAttribute('list', list.id);
  for (const name of Intl.supportedValuesOf?.('timeZone') || []) list.append(new Option('', name));
  host.append(list);
  browser.hidden = !here || here === page.me().time_zone;
}
