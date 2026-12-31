'use strict';
// Password and Authentication (Manage account): the password, the authenticator app with its recovery
// codes, and the passkeys, one under another. Only one of them is being changed at a time.
import { actions, button, help, node } from '../shared/account-parts.js';
import { mountPassword } from './password.js';
import { mountSecondFactor } from './second-factor.js';
import { mountPasskeys } from './passkeys.js';

export async function mountSecurity(host, page) {
  let disposed = false;
  host.classList.add('account-parts');
  const parts = [mountPassword, mountSecondFactor, mountPasskeys].map((mount) => {
    const box = node('div', '', 'account-section'), part = { box, busy: false, kept: false };
    const others = (work) => { for (const other of parts) if (other !== part && !other.kept) work(other); };
    host.append(box);
    // Each part returns the function that draws it. `kept` marks words that show only once (new recovery codes).
    const read = mount(box, page, {
      // An answer that comes after the page closed, or after a step opened here, draws nothing.
      gone: () => disposed || part.busy,
      reload: (note) => part.load(note),
      show(content, kept = false) {
        if (disposed) return;
        others((other) => { if (other.busy) void other.load(); });
        part.busy = true; part.kept = kept;
        box.replaceChildren(...content);
        box.querySelector('input,button')?.focus({ preventScroll: true });
      },
      // A change that re-issued this sign-in carries its new CSRF token, and can change the other parts.
      adopt(data) {
        if (data?.csrf_token) { page.signedInAgain(data.csrf_token); others((other) => { if (!other.busy) void other.load(); }); }
        return data;
      },
    });
    part.load = async (note) => {
      part.busy = part.kept = false;
      try { await read(note); } catch (error) { box.hidden = false; box.replaceChildren(help(error.message), actions(button('Try again', '', () => part.load()))); }
    };
    return part;
  });
  await Promise.all(parts.map((part) => part.load()));
  return () => { disposed = true; };
}
