(() => {
  const { hostname, pathname, protocol } = window.location;
  const legacyGame = () => window.location.hash.startsWith('#/');
  if (protocol !== 'https:' || !['santasec.ru', 'www.santasec.ru'].includes(hostname) ||
      !['/', '/trees'].includes(pathname) || legacyGame()) return;

  const counter = Number(document.currentScript.dataset.counter);
  const source = 'https://mc.yandex.ru/metrika/tag.js?id=' + counter;
  if (Array.from(document.scripts).some(script => script.src === source)) return;

  window.ym ||= function () { (window.ym.a ||= []).push(arguments); };
  window.ym.l = Date.now();
  const tag = document.createElement('script');
  tag.async = true;
  tag.src = source;
  document.head.append(tag);

  const url = new URL(window.location.href);
  url.hash = '';
  window.ym(counter, 'init', {
    ssr: true,
    webvisor: true,
    clickmap: true,
    ecommerce: 'dataLayer',
    referrer: document.referrer,
    url: url.href,
    accurateTrackBounce: true,
    trackLinks: true,
  });

  function stopOnGame() {
    if (!legacyGame()) return;
    window.ym(counter, 'destruct');
    window.removeEventListener('hashchange', stopOnGame, true);
  }
  window.addEventListener('hashchange', stopOnGame, true);
})();
