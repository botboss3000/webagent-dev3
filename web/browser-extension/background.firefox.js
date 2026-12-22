// Firefox build's background (desktop and Android): the shared core with the content-script driver.
import {start} from './core.js';
import {driver} from './driver-dom.js';

start(driver);
