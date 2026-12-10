const cityDate = new Intl.DateTimeFormat('en-CA', {
  timeZone: 'Asia/Yekaterinburg', year: 'numeric', month: 'numeric', day: 'numeric',
});
const pluralRules = new Intl.PluralRules('ru');
const dayLabels = { one: 'день', few: 'дня', many: 'дней' };

export function newYearCountdown(now = new Date()) {
  const { year, month, day } = Object.fromEntries(cityDate.formatToParts(now)
    .map(({ type, value }) => [type, Number(value)]));
  const celebrated = month === 1 && day === 1;
  const days = celebrated ? 0 : (Date.UTC(year + 1, 0, 1) - Date.UTC(year, month - 1, day)) / 86_400_000;
  return { days, unit: dayLabels[pluralRules.select(days)], celebrated };
}

function showCountdown(countdown) {
  const label = countdown.querySelector('[data-countdown-label]');
  const value = countdown.querySelector('time');
  const days = countdown.querySelector('[data-countdown-days]');
  const unit = countdown.querySelector('[data-countdown-unit]');

  function update() {
    const remaining = newYearCountdown();
    label.textContent = remaining.celebrated ? 'С Новым годом!' : 'До Нового года';
    countdown.toggleAttribute('data-celebrated', remaining.celebrated);
    countdown.toggleAttribute('data-three-digits', remaining.days >= 100);
    value.hidden = remaining.celebrated;
    value.dateTime = `P${remaining.days}D`;
    days.textContent = remaining.days;
    unit.textContent = remaining.unit;
    countdown.hidden = false;
  }

  update();
  setInterval(update, 15_000);
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) update();
  });
}

function enableTreeDepth(hero) {
  if (!CSS.supports('mask-composite', 'exclude')) return;
  const photo = hero.querySelector('.hero-scene img');
  const title = hero.querySelector('[data-hero-depth]');
  const countdown = hero.querySelector('[data-new-year]');

  function alignMask() {
    const frame = photo.getBoundingClientRect();
    let heading = title.getBoundingClientRect();
    if (!photo.naturalWidth || !frame.width || !heading.width) return;
    if (hero.hasAttribute('data-featured-tree') && !photo.dataset.treeMask) return;

    const scale = Math.max(frame.width / photo.naturalWidth, frame.height / photo.naturalHeight);
    const width = photo.naturalWidth * scale;
    const height = photo.naturalHeight * scale;
    const focus = Number(photo.dataset.treeFocus);
    if (Number.isFinite(focus)) {
      const mobile = matchMedia('(max-width: 720px), (max-width: 1120px) and (orientation: portrait)').matches;
      const excess = width - frame.width;
      const position = excess > 1 ? (focus * width - frame.width * (mobile ? .58 : .60)) / excess : .5;
      const x = Math.max(0, Math.min(1, position));
      photo.style.objectPosition = `${x * 100}% 50%`;
      const treeCenter = frame.left - excess * x + focus * width;
      const oldShift = parseFloat(countdown.style.getPropertyValue('--featured-countdown-shift')) || 0;
      const anchor = Math.max(frame.left + 18, Math.min(frame.right - heading.width - 18, treeCenter - heading.width * .79));
      countdown.style.setProperty('--featured-countdown-shift', `${anchor - heading.left + oldShift}px`);
      heading = title.getBoundingClientRect();
    }
    const [x, y] = getComputedStyle(photo).objectPosition.split(' ').map(value => parseFloat(value) / 100);
    const left = frame.left + (frame.width - width) * x - heading.left;
    const top = frame.top + (frame.height - height) * y - heading.top;
    const mask = photo.dataset.treeMask || (photo.currentSrc.endsWith('-mobile.webp')
      ? '/assets/yekaterinburg-tree-mask-mobile.png' : '/assets/yekaterinburg-tree-mask.png');

    // Match object-fit: cover so that each masked branch stays on the photograph.
    title.style.setProperty('--tree-mask', `url('${mask}')`);
    title.style.setProperty('--tree-mask-size', `${width}px ${height}px`);
    title.style.setProperty('--tree-mask-position', `${left}px ${top}px`);
    title.dataset.depth = '';
  }

  const observer = new ResizeObserver(alignMask);
  observer.observe(photo);
  observer.observe(title);
  photo.addEventListener('load', alignMask);
  window.addEventListener('resize', alignMask, { passive: true });
  alignMask();
  return alignMask;
}

async function showFeaturedTree(hero, tree, alignMask, isCurrent) {
  if (!tree || !/^[0-9a-f-]{36}$/.test(tree.id)) return false;
  const base = '/api/trees/' + tree.id;
  const picture = hero.querySelector('.hero-scene');
  const old = picture.querySelector('img');
  const photo = new Image();
  photo.src = base + '/photo';
  const hasMask = Number.isFinite(tree.focus);
  const maskUrl = hasMask ? tree.maskUrl || base + '/mask' : '';
  const mask = new Image();
  if (maskUrl) mask.src = maskUrl;
  await Promise.all([photo.decode(), maskUrl ? mask.decode() : null]);
  if (!isCurrent()) return false;
  const country = new Intl.DisplayNames(['ru'], { type: 'region' }).of(tree.country);
  const place = tree.city + ', ' + country;
  if (hasMask) {
    old.dataset.treeMask = maskUrl;
    old.dataset.treeFocus = tree.focus;
  } else {
    delete old.dataset.treeMask;
    delete old.dataset.treeFocus;
    old.style.removeProperty('object-position');
    hero.querySelector('[data-hero-depth]').removeAttribute('data-depth');
    hero.querySelector('[data-new-year]').style.removeProperty('--featured-countdown-shift');
  }
  old.width = photo.naturalWidth;
  old.height = photo.naturalHeight;
  old.alt = 'Новогодняя ёлка из витрины · ' + place;
  hero.dataset.featuredTree = '';
  old.src = photo.src;
  picture.querySelector('source')?.remove();
  const credit = hero.querySelector('[data-hero-tree-credit]');
  credit.textContent = place;
  credit.hidden = false;
  await old.decode();
  if (!isCurrent()) return false;
  alignMask?.();
  return true;
}

async function loadFeaturedTree(showTree) {
  try {
    let previous;
    try { previous = sessionStorage.getItem('santasec-featured-tree'); }
    catch { /* Rotation is available without tab storage. */ }
    const query = previous ? '?' + new URLSearchParams({ previous }) : '';
    const response = await fetch('/api/trees/featured' + query);
    if (!response.ok) return;
    const tree = await response.json();
    if (!await showTree(tree)) return;
    try { sessionStorage.setItem('santasec-featured-tree', tree.id); }
    catch { /* The selected image remains visible. */ }
  } catch {
    // Keep the original scene when the featured photo is unavailable.
  }
}

export function startHero(hero) {
  showCountdown(hero.querySelector('[data-new-year]'));
  const alignMask = enableTreeDepth(hero);
  let version = 0;
  const showTree = tree => {
    const current = ++version;
    return showFeaturedTree(hero, tree, alignMask, () => current === version);
  };
  if (location.pathname === '/' && !location.hash.startsWith('#/')) loadFeaturedTree(showTree);
  return showTree;
}
