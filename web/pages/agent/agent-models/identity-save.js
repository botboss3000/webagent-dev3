'use strict';
// One save of agent identity fields (PUT /models/agents/<id>/identity) that only sends its own
// fields: `change(live)` builds them from the identity as it is now. Another save moving the
// revision first is retried once.
export async function saveIdentity(request, path, change) {
  for (let tries = 0; ; tries++) {
    const live = await request(path);
    try { return await request(path, 'PUT', {revision: live.revision, ...change(live)}); }
    catch (error) { if (error.status !== 409 || tries) throw error; }
  }
}
