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

export async function uploadPortrait(input) {
  const file = input.files[0];
  const picker = input.closest('.portrait-picker');
  const error = picker.querySelector('[data-avatar-error]');
  const submit = input.form.querySelector('[type=submit]');
  error.hidden = true;
  if (!file) return;
  submit.disabled = true;
  try {
    if (file.size > 12 * 1024 * 1024) throw new Error('Выберите фото размером до 12 МБ.');
    const image = await createImageBitmap(file).catch(() => { throw new Error('Не удалось открыть фото.'); });
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 256;
    const context = canvas.getContext('2d');
    const size = Math.min(image.width, image.height);
    context.fillStyle = '#ede7db';
    context.fillRect(0, 0, 256, 256);
    context.drawImage(image, (image.width - size) / 2, (image.height - size) / 2, size, size, 0, 0, 256, 256);
    image.close();
    let value = canvas.toDataURL('image/jpeg', .84);
    if (value.length > 55_000) value = canvas.toDataURL('image/jpeg', .67);
    if (input.files[0] !== file) return;
    const choice = picker.querySelector('.portrait-uploaded');
    const radio = choice.querySelector('input');
    choice.querySelector('[data-avatar-preview]').innerHTML = portrait(value, '');
    choice.hidden = false;
    radio.value = value;
    radio.checked = true;
  } catch (problem) {
    if (input.files[0] === file) {
      error.textContent = problem.message;
      error.hidden = false;
    }
  } finally {
    if (input.files[0] === file) {
      submit.disabled = false;
      input.value = '';
    }
  }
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

export function sealedLetter(automatic = false) {
  return `<section class="letter-show" data-letter-phase="sealed">
    <button type="button" class="letter-trigger${automatic ? ' automatic' : ''}" data-action="reveal"${automatic ? ' disabled' : ''}>
      <span class="letter-image">
        ${envelope()}
        <img class="envelope-photo" src="/assets/envelope.webp" alt="" width="1100" height="881">
      </span>
      <span class="btn btn-primary">Развязать ленту</span>
    </button>
    <div data-letter-result hidden inert></div>
  </section>`;
}

export function packingLetter(face) {
  return `<div class="letter-show letter-pack" data-letter-phase="sealed">
    <div class="letter-image">${envelope()}</div>
    <template data-pack-face>${face}</template>
  </div>`;
}

async function playPhase(scene, phase) {
  scene.dataset.letterPhase = phase;
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  await Promise.allSettled((scene.getAnimations?.({ subtree: true }) || []).map(animation => animation.finished));
}

export async function playReveal(scene, face, result) {
  const slot = scene.querySelector('[data-letter-result]');
  scene.querySelector('[data-note-face]').innerHTML = face;
  slot.replaceChildren(result);
  slot.hidden = false;
  const trigger = scene.querySelector('.letter-trigger');
  trigger.setAttribute('aria-busy', 'true');
  trigger.querySelector('.btn').textContent = 'Открываем письмо…';
  await playPhase(scene, 'opening');
  if (!scene.isConnected) return;
  scene.dataset.letterPhase = 'opened';
  slot.inert = false;
  slot.querySelector('h2')?.focus({ preventScroll: true });
}

export async function playPack(scene) {
  scene.querySelector('[data-note-face]').append(scene.querySelector('[data-pack-face]').content);
  await playPhase(scene, 'packing');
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
