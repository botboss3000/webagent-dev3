// Makes lucide.createIcons() draw only new placeholders. Lucide copies data-lucide onto every svg it
// draws, so each later call redrew every icon on the page. Loaded as a plain script right after the
// vendored lucide; it drops that marker from drawn icons after each call.
(function (root) {
  const lucide = root.lucide;
  if (!lucide || typeof lucide.createIcons !== 'function') return;
  const createIcons = lucide.createIcons;
  lucide.createIcons = function (options) {
    createIcons(options);
    for (const svg of root.document.querySelectorAll('svg.lucide[data-lucide]')) svg.removeAttribute('data-lucide');
  };
})(globalThis);
