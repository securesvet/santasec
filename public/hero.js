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

const sampleSide = 96;
const flatTreeHero = '(max-width: 720px), (max-width: 1120px) and (orientation: portrait), (max-width: 1120px) and (pointer: coarse) and (hover: none)';

function foregroundAlpha(image) {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = sampleSide;
  const context = canvas.getContext('2d');
  context.drawImage(image, 0, 0, sampleSide, sampleSide);
  return context.getImageData(0, 0, sampleSide, sampleSide).data;
}

function treeCoverage(alpha, scene, text, from, to) {
  const top = Math.max(0, Math.floor((text.top + text.height * from - scene.top) * sampleSide / scene.height));
  const bottom = Math.min(sampleSide, Math.ceil((text.top + text.height * to - scene.top) * sampleSide / scene.height));
  if (bottom <= top) return () => 0;

  const sums = new Float32Array(sampleSide + 1);
  for (let x = 0; x < sampleSide; x++) {
    let opacity = 0;
    for (let y = top; y < bottom; y++) opacity += alpha[(y * sampleSide + x) * 4 + 3];
    sums[x + 1] = sums[x] + opacity / (255 * (bottom - top));
  }

  function integral(screenX) {
    const x = Math.max(0, Math.min(sampleSide, (screenX - scene.left) * sampleSide / scene.width));
    const i = Math.floor(x);
    return sums[i] + (i < sampleSide ? (x - i) * (sums[i + 1] - sums[i]) : 0);
  }

  return (left, width) => (integral(left + width) - integral(left)) * scene.width / (sampleSide * width);
}

function placeNumber(alpha, scene, heading, anchor, min, max, movable) {
  const coverage = treeCoverage(alpha, scene, heading, .16, .86);
  const edges = [[.16, .39], [.39, .62], [.62, .86]]
    .map(([from, to]) => treeCoverage(alpha, scene, heading, from, to));
  const width = heading.width;
  let best = null;
  let bestScore = Infinity;

  function consider(left) {
    const overlap = coverage(left, width);
    // Keep the middle of the glyphs clear and allow branches at the outer edges.
    if (overlap < .012 || overlap > .15) return;
    if (edges.some(band => band(left + width * .22, width * .56) > .035)) return;
    const score = Math.abs(overlap - .065) + Math.abs(left - anchor) / (max - min + width) * .24;
    if (score < bestScore) {
      best = left;
      bestScore = score;
    }
  }

  consider(anchor);
  if (movable) {
    for (let left = min; left < max; left += Math.max(2, Math.min(5, width * .02))) consider(left);
    consider(max);
  }
  return best;
}

function enableTreeDepth(hero) {
  const photo = hero.querySelector('.hero-scene img');
  const foreground = hero.querySelector('.hero-tree-foreground');
  const number = hero.querySelector('[data-countdown-days]');
  const countdown = hero.querySelector('[data-new-year]');
  const flat = matchMedia(flatTreeHero);
  let alpha;
  let focus;

  function align() {
    const frame = photo.getBoundingClientRect();
    const heading = number.getBoundingClientRect();
    if (!photo.naturalWidth || !frame.width || !frame.height) return;

    const featured = hero.hasAttribute('data-featured-tree');
    const scale = Math.max(frame.width / photo.naturalWidth, frame.height / photo.naturalHeight);
    const width = photo.naturalWidth * scale;
    const height = photo.naturalHeight * scale;
    const positionable = featured && Number.isFinite(focus);
    hero.style.removeProperty('--hero-image-position');
    const [defaultX, defaultY] = getComputedStyle(photo).objectPosition.split(' ').map(value => parseFloat(value) / 100);
    const excess = width - frame.width;
    const centers = flat.matches ? [.58] : [.60, .70, .80, .44, .34];
    const positions = positionable && excess > 1
      ? centers.map(center => Math.max(0, Math.min(1, (focus * width - frame.width * center) / excess)))
      : [positionable ? .5 : defaultX];
    const y = positionable ? .5 : defaultY;
    let position = positions[0];
    let left = null;
    const previousShift = parseFloat(countdown.style.getPropertyValue('--countdown-shift')) || 0;
    const anchor = heading.left - previousShift;
    if (!flat.matches && alpha && heading.width && heading.height) {
      const minimum = frame.left + 18;
      const maximum = frame.right - Math.max(countdown.offsetWidth, heading.width) - 18;
      if (maximum >= minimum) {
        for (const x of new Set(positions)) {
          const scene = {
            left: frame.left - excess * x,
            top: frame.top + (frame.height - height) * y,
            width,
            height,
          };
          left = placeNumber(alpha, scene, heading, anchor, minimum, maximum, featured);
          if (left !== null) {
            position = x;
            break;
          }
        }
      }
    }

    if (positionable) hero.style.setProperty('--hero-image-position', `${position * 100}% 50%`);
    countdown.style.setProperty('--countdown-shift', `${left === null ? 0 : left - anchor}px`);
    foreground.hidden = left === null;
    hero.toggleAttribute('data-tree-depth', left !== null);
  }

  const observer = new ResizeObserver(align);
  observer.observe(photo);
  observer.observe(number);
  flat.addEventListener('change', align);
  photo.addEventListener('load', align);
  window.addEventListener('resize', align, { passive: true });

  return (image, newFocus) => {
    focus = newFocus;
    alpha = image ? foregroundAlpha(image) : null;
    if (image) {
      image.alt = '';
      foreground.replaceChildren(image);
      foreground.style.setProperty('--foreground-image', `url("${image.src}")`);
    } else {
      foreground.replaceChildren();
      foreground.style.removeProperty('--foreground-image');
    }
    align();
  };
}

async function loadImage(url) {
  const image = new Image();
  image.src = url;
  await image.decode();
  return image;
}

async function showFeaturedTree(hero, tree, setForeground, isCurrent) {
  if (!tree || !/^[0-9a-f-]{36}$/.test(tree.id)) return false;
  const base = '/api/trees/' + tree.id;
  const picture = hero.querySelector('.hero-scene');
  const background = picture.querySelector('img');
  const foregroundUrl = Number.isFinite(tree.focus) ? tree.foregroundUrl || base + '/foreground' : null;
  const [photo, foreground] = await Promise.all([
    loadImage(base + '/photo'),
    foregroundUrl ? loadImage(foregroundUrl) : null,
  ]);
  if (!isCurrent()) return false;
  const country = new Intl.DisplayNames(['ru'], { type: 'region' }).of(tree.country);
  const place = tree.city + ', ' + country;
  setForeground(null);
  background.width = photo.naturalWidth;
  background.height = photo.naturalHeight;
  background.alt = 'Новогодняя ёлка из витрины · ' + place;
  hero.dataset.featuredTree = '';
  background.src = photo.src;
  picture.querySelector('source')?.remove();
  const credit = hero.querySelector('[data-hero-tree-credit]');
  credit.textContent = place;
  credit.hidden = false;
  await background.decode();
  if (!isCurrent()) return false;
  setForeground(foreground, tree.focus);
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
    if (!tree || !await showTree(tree)) return;
    try { sessionStorage.setItem('santasec-featured-tree', tree.id); }
    catch { /* The selected image remains visible. */ }
  } catch {
    // Keep the original scene when the featured photo is unavailable.
  }
}

function initializePinnedTree(hero, picture, setForeground, loadDefaultForeground) {
  const background = picture.querySelector('img');
  const credit = hero.querySelector('[data-hero-tree-credit]');
  const country = new Intl.DisplayNames(['ru'], { type: 'region' }).of(picture.dataset.country);
  credit.textContent += ', ' + country;
  background.alt = 'Новогодняя ёлка из витрины · ' + credit.textContent;
  const focus = Number(picture.dataset.focus);
  if (Number.isFinite(focus)) setForeground(null, focus);
  const flat = matchMedia(flatTreeHero);

  function loadForeground() {
    if (flat.matches || !Number.isFinite(focus)) return;
    flat.removeEventListener('change', loadForeground);
    loadImage(`/api/trees/${picture.dataset.homePhoto}/foreground`).then(image => {
      if (hero.hasAttribute('data-featured-tree')) setForeground(image, focus);
    }).catch(() => undefined);
  }

  function restoreDefault() {
    const fallback = hero.querySelector('template[data-hero-fallback]').content.querySelector('picture');
    const image = fallback.querySelector('img');
    flat.removeEventListener('change', loadForeground);
    hero.removeAttribute('data-featured-tree');
    credit.hidden = true;
    background.width = image.width;
    background.height = image.height;
    background.alt = image.alt;
    picture.prepend(fallback.querySelector('source').cloneNode(true));
    background.src = image.getAttribute('src');
    setForeground(null);
    flat.addEventListener('change', loadDefaultForeground);
    loadDefaultForeground();
  }

  if (background.complete && !background.naturalWidth) {
    restoreDefault();
  } else {
    background.addEventListener('error', restoreDefault, { once: true });
    flat.addEventListener('change', loadForeground);
    loadForeground();
  }
}

export function startHero(hero) {
  showCountdown(hero.querySelector('[data-new-year]'));
  const setForeground = enableTreeDepth(hero);
  let version = 0;
  const showTree = tree => {
    const current = ++version;
    return showFeaturedTree(hero, tree, setForeground, () => current === version);
  };
  if (location.pathname === '/' && !location.hash.startsWith('#/')) {
    const flat = matchMedia(flatTreeHero);
    function loadDefaultForeground() {
      if (flat.matches || hero.hasAttribute('data-featured-tree')) return;
      flat.removeEventListener('change', loadDefaultForeground);
      loadImage('/assets/yekaterinburg-tree-foreground.webp').then(image => {
        if (!hero.hasAttribute('data-featured-tree')) setForeground(image);
      }).catch(() => undefined);
    }
    const scene = hero.querySelector('.hero-scene');
    if (scene.dataset.homePhoto) {
      initializePinnedTree(hero, scene, setForeground, loadDefaultForeground);
    } else {
      flat.addEventListener('change', loadDefaultForeground);
      loadDefaultForeground();
      loadFeaturedTree(showTree);
    }
  }
  return showTree;
}
