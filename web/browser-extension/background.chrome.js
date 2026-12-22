// Chrome build's background: the shared core with the debugger driver.
import {start} from './core.js';
import {driver} from './driver-cdp.js';

start(driver);
