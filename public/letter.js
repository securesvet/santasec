export const portraits = {
  '': ['', 'Инициал'],
  fox: ['🦊', 'Лиса'],
  bear: ['🐻', 'Медведь'],
  deer: ['🦌', 'Олень'],
  owl: ['🦉', 'Сова'],
  rabbit: ['🐰', 'Заяц'],
  penguin: ['🐧', 'Пингвин'],
  cat: ['🐱', 'Кот'],
  snowman: ['⛄', 'Снеговик'],
};

export function photoSource(avatar) {
  if (/^photo:[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(avatar || '')) return '/avatars/' + avatar.slice(6);
  if (/^data:image\/jpeg;base64,[A-Za-z0-9+/=]+$/.test(avatar || '')) return avatar;
  return '';
}

export function portrait(avatar, name, hat = false) {
  const key = Object.hasOwn(portraits, avatar) ? avatar : '';
  const [emoji] = portraits[key];
  const photo = photoSource(avatar);
  const initial = Array.from((name || '').trim().toLocaleUpperCase('ru'))[0] || '•';
  const face = emoji || ({ '<': '&lt;', '>': '&gt;', '&': '&amp;' })[initial] || initial;
  return `<span class="portrait" data-portrait="${key || 'initial'}" aria-hidden="true">
    ${photo ? `<img class="portrait-photo" src="${photo}" alt="" width="256" height="256">` : `<span class="portrait-face">${face}</span>`}
    ${hat ? '<img class="portrait-hat" src="/assets/santa-hat.png" width="64" height="64" alt="">' : ''}
  </span>`;
}

function envelope() {
  return `<span class="envelope-art" aria-hidden="true">
    <span class="envelope">
      <span class="envelope-base"></span>
      <span class="envelope-flap"></span>
      <span class="envelope-note">
        <span class="note-inner">
          <span class="note-back"><img src="/assets/santa-hat.png" alt="" width="44" height="44"></span>
          <span class="note-face" data-note-face></span>
        </span>
      </span>
      <span class="envelope-pocket"></span>
      <span class="envelope-band"></span>
      <span class="envelope-knot">
        <span class="ribbon-loop loop-left"></span><span class="ribbon-loop loop-right"></span>
        <span class="ribbon-tail tail-left"></span><span class="ribbon-tail tail-right"></span>
        <span class="envelope-wax"></span>
      </span>
    </span>
  </span>`;
}

export function packingLetter(face) {
  return `<div class="letter-show letter-pack" data-letter-phase="sealed">
    <div class="letter-image">${envelope()}</div>
    <template data-pack-face>${face}</template>
  </div>`;
}

// Twenty poses of the same sheet, rendered in reading order in a 5 × 4 atlas.
// Only the blank paper is pre-rendered. The live card shows through as it flattens.
export async function playReveal(scene, slot) {
  const atlas = scene?.querySelector('[data-paper]');
  if (!atlas || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  // Keep the preview in place while loading. Never block a reveal on a slow image.
  const ready = await Promise.race([
    atlas.decode().then(() => true, () => false),
    new Promise(resolve => setTimeout(() => resolve(false), 600)),
  ]);
  if (!ready || !scene.isConnected) return;
  const paper = document.createElement('div');
  paper.className = 'unfold-paper';
  paper.setAttribute('aria-hidden', 'true');
  paper.style.setProperty('--sheet', `url("${atlas.src}")`);
  const start = scene.offsetHeight;
  const width = scene.clientWidth;
  const origin = atlas.parentElement.getBoundingClientRect();
  const center = origin.top + origin.height / 2 - scene.getBoundingClientRect().top;
  const scale = atlas.offsetWidth / 5 / (width * 1.05);
  scene.dataset.unfold = '';
  scene.append(slot);
  const height = slot.offsetHeight;
  // Keep the ball round on narrow screens and long letters readable from the top.
  const sheet = Math.min(height, width * 1.18);
  const round = width * atlas.naturalHeight * 5 / (sheet * atlas.naturalWidth * 4);
  paper.style.height = sheet * 1.05 + 'px';
  slot.replaceWith(paper);
  paper.append(slot);
  // Keep the fold, rotation and ink in sync at eight frames per second.
  const frameMs = 125;
  const poses = [0, 0, 1, 3, 4, 5, 7, 8, 10, 11, 12, 14, 15, 17, 18, 19];
  const frames = poses.map(i => {
    const position = `${i % 5 * 25}% ${Math.floor(i / 5) * 100 / 3}%`;
    return { backgroundPosition: position, maskPosition: position };
  });
  const reveal = (offset, size, opacity) => ({
    offset, opacity,
    maskSize: `${size * 100}% ${size * sheet}px`,
    maskPosition: `50% ${(.44 - size / 2) * sheet}px`,
  });
  const timing = {
    duration: poses.length * frameMs,
    easing: `steps(${poses.length}, jump-none)`,
    fill: 'both',
  };
  const animations = [
    scene.animate([
      { height: start + 'px' },
      { height: start + 'px', offset: 0.25 },
      { height: sheet + 'px', offset: 0.8 },
      { height: sheet + 'px' },
    ], timing),
    paper.animate(frames, timing),
    paper.animate([
      { transform: `translateY(${center - sheet / 2}px) rotate(-16deg) scale(${scale}) scaleY(${round})` },
      { transform: `translateY(${start * .46 - sheet / 2}px) rotate(9deg) scale(1.13) scaleY(${round})`, offset: .2 },
      { transform: 'translateY(0) rotate(-3deg) scale(.99)', offset: .64 },
      { transform: 'none' },
    ], timing),
    slot.animate([
      reveal(0, 0, 0),
      reveal(.42, 0, 0),
      reveal(.71, .93, .91),
      reveal(1, 2.65, 1),
    ], timing),
  ];
  await Promise.allSettled(animations.map(animation => animation.finished));
  animations.forEach(animation => animation.cancel());
  paper.replaceWith(slot);
  if (height > sheet && scene.isConnected) {
    await scene.animate([{ height: sheet + 'px' }, { height: height + 'px' }],
      { duration: 2 * frameMs, easing: 'steps(2, end)' }).finished.catch(() => {});
  }
}

export async function playPack(scene) {
  scene.querySelector('[data-note-face]').append(scene.querySelector('[data-pack-face]').content);
  scene.dataset.letterPhase = 'packing';
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  await Promise.allSettled((scene.getAnimations?.({ subtree: true }) || []).map(animation => animation.finished));
}

export async function stormTransition(update) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
    update();
    return;
  }
  const storm = document.createElement('div');
  storm.className = 'draw-storm';
  storm.setAttribute('aria-hidden', 'true');
  document.body.append(storm);
  try {
    await storm.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 930, fill: 'forwards', easing: 'ease-in' }).finished;
    update();
    await storm.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 910, fill: 'forwards', easing: 'ease-out' }).finished;
  } finally {
    storm.remove();
  }
}
