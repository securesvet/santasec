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

  function alignMask() {
    const frame = photo.getBoundingClientRect();
    const heading = title.getBoundingClientRect();
    if (!photo.naturalWidth || !frame.width || !heading.width) return;

    const scale = Math.max(frame.width / photo.naturalWidth, frame.height / photo.naturalHeight);
    const width = photo.naturalWidth * scale;
    const height = photo.naturalHeight * scale;
    const [x, y] = getComputedStyle(photo).objectPosition.split(' ').map(value => parseFloat(value) / 100);
    const left = frame.left + (frame.width - width) * x - heading.left;
    const top = frame.top + (frame.height - height) * y - heading.top;
    const mask = photo.currentSrc.endsWith('-mobile.webp') ? 'yekaterinburg-tree-mask-mobile.png' : 'yekaterinburg-tree-mask.png';

    // Match object-fit: cover so that each masked branch stays on the photograph.
    title.style.setProperty('--tree-mask', `url('/assets/${mask}')`);
    title.style.setProperty('--tree-mask-size', `${width}px ${height}px`);
    title.style.setProperty('--tree-mask-position', `${left}px ${top}px`);
    title.dataset.depth = '';
  }

  const observer = new ResizeObserver(alignMask);
  observer.observe(photo);
  observer.observe(title);
  photo.addEventListener('load', alignMask);
  alignMask();
}

export function startHero(hero) {
  showCountdown(hero.querySelector('[data-new-year]'));
  enableTreeDepth(hero);
}
