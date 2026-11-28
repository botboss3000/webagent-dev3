// One back-press stack for the whole app: this path re-exports the shell's copy, so a ported
// component's claimed press (an expanded activity group, a drill-down) is the one the shell's
// popstate listener consumes instead of navigating to the previous route.
export * from '../../../shell/history-back.js';
