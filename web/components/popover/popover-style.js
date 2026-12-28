import { loadStyle } from './load-style.js';
export { loadStyle };

const CSS = new URL('./popover.css', import.meta.url).href;
/** The popover's own stylesheet, requested as soon as this module loads. */
export const popoverStyle = () => loadStyle(CSS);
if (typeof document !== 'undefined') popoverStyle();
