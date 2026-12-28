'use strict';
// The width at which a view counts as narrow, for whatever adapts to its own width (beside an open
// chat a wide window can leave it narrow): the data table, the usage chart, the Sessions table.
// The phone layout of the whole app is another matter: a window of 800px or less.

/** A view this wide, in px, or narrower is narrow. CSS can't read it: `@container (max-width: 500px)`. */
export const NARROW = 500;

export const isNarrow = width => width <= NARROW;
