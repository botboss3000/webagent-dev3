// Asks whether to link this browser to another account than the one it was linked to last.
// The service worker opened this window and waits for the answer; closing it means no.
const $ = id => document.getElementById(id);
(async () => {
  const ask = await chrome.runtime.sendMessage({type: 'confirm-state'});
  if (!ask?.id) { window.close(); return; }
  if (ask.store) {
    // Firefox's own question follows the first press; only its answer counts.
    $('other').hidden = true;
    $('store').hidden = false;
    document.title = 'Save this sign-in?';
    $('ask').textContent = ask.update ? `Update the saved sign-in for ${ask.site}?` : `Save the sign-in for ${ask.site}?`;
    $('what').replaceChildren('The user name ', Object.assign(document.createElement('strong'), {textContent: ask.user}),
      ' and its password go to your account, so that your agent can sign in there when this browser is closed.');
    const done = async yes => { await chrome.runtime.sendMessage({type: 'confirm-answer', id: ask.id, link: yes}); window.close(); };
    $('allow').onclick = () => chrome.permissions.request({data_collection: ['authenticationInfo']}).then(done, () => done(false));
    $('no').onclick = () => done(false);
    $('no').focus();
    // A press that was on its way when the window opened is no answer.
    setTimeout(() => { $('allow').disabled = false; }, 600);
    return;
  }
  const question = $('question');
  question.replaceChildren('Link to ', Object.assign(document.createElement('strong'), {textContent: ask.account}),
    ` on ${ask.host}? It was last linked to ${ask.previous}` + (ask.previous_host && ask.previous_host !== ask.host ? ` on ${ask.previous_host}.` : '.'));
  const answer = link => async () => {
    $('link').disabled = $('keep').disabled = true;
    await chrome.runtime.sendMessage({type: 'confirm-answer', id: ask.id, link});
    window.close();
  };
  $('link').onclick = answer(true);
  $('keep').onclick = answer(false);
  $('link').disabled = $('keep').disabled = false;
  $('keep').focus();
})();
