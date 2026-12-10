(() => {
  const root = document.documentElement;
  const game = /^\/game\/([a-z0-9-]+)(?:\/|$)/.exec(location.pathname);
  let muted = Boolean(game) || /^#\/(manage|play|join)(?:\/|$)/.test(location.hash);
  if (game) {
    try { muted = sessionStorage.getItem('santasec-header:' + game[1]) !== 'festive'; }
    catch { /* Start with the quiet header when tab storage is unavailable. */ }
  }
  root.toggleAttribute('data-muted-header', muted);
  root.classList.add('m-enter');
  setTimeout(() => root.classList.add('m-enter-done'), 700);
})();
