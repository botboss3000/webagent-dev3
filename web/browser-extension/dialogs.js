// Firefox only (driver-dom.js): put into the page's own script world of an agent tab, since an
// extension there cannot answer a dialog the page opens and a real one would stop the page and
// the agent's scripts. alert() returns at once, confirm() as cancelled, prompt() as cancelled,
// and page.js (the extension's world) is told, so the action result reports it; so is a popup
// window the page opens. During the
// person's take-over (page.js marks the page) the page's own dialogs show as usual. A dialog the
// page opens before this runs on a new page, and "leave this page?" questions, stay real.
(() => {
  if (window.__webagentDialogs) return;
  const real = {alert: window.alert, confirm: window.confirm, prompt: window.prompt};
  const tell = (type, message) => document.dispatchEvent(new CustomEvent('webagent-dialog',
    {detail: JSON.stringify({type, message: String(message ?? '')})}));
  const person = () => document.documentElement?.hasAttribute('data-webagent-user') === true;
  const answer = {alert: undefined, confirm: false, prompt: null};
  for (const type of ['alert', 'confirm', 'prompt']) {
    window[type] = function (...args) {
      if (person()) return real[type].apply(this, args);
      tell(type, args[0]);
      return answer[type];
    };
  }
  // Firefox gives a popup window no opener tab, so the extension cannot tell it came from this
  // page; it only reports that the page opened one (core.js newTabs).
  const open = window.open;
  window.open = function (...args) {
    const opened = open.apply(this, args);
    if (opened && args[2]) tell('popup', args[0]);
    return opened;
  };
  Object.defineProperty(window, '__webagentDialogs', {value: true});
})();
