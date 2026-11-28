// Loads popover.css once, wherever the popover is first opened.
const CSS = new URL('./popover.css', import.meta.url).href;
if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
