import { onMount } from 'solid-js';
import { render } from 'solid-js/web';
import { portrait } from '../public/letter.js';

function AvatarCrop(props) {
  const image = props.image;
  const shortestSide = Math.min(image.width, image.height);
  let centerX = image.width / 2;
  let centerY = image.height / 2;
  let zoom = 1;
  let pointer;
  let canvas;
  let dialog;
  const cropSize = () => shortestSide / zoom;

  function draw() {
    const size = cropSize();
    const half = size / 2;
    centerX = Math.max(half, Math.min(image.width - half, centerX));
    centerY = Math.max(half, Math.min(image.height - half, centerY));
    const context = canvas.getContext('2d');
    context.fillStyle = '#ede7db';
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(image, centerX - half, centerY - half, size, size, 0, 0, canvas.width, canvas.height);
  }

  function startDrag(event) {
    if (pointer || event.button !== 0) return;
    canvas.setPointerCapture(event.pointerId);
    pointer = { id: event.pointerId, x: event.clientX, y: event.clientY };
  }

  function drag(event) {
    if (pointer?.id !== event.pointerId) return;
    const scale = cropSize() / canvas.getBoundingClientRect().width;
    centerX -= (event.clientX - pointer.x) * scale;
    centerY -= (event.clientY - pointer.y) * scale;
    pointer.x = event.clientX;
    pointer.y = event.clientY;
    draw();
  }

  function moveWithKeys(event) {
    const direction = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
    if (!Array.isArray(direction)) return;
    event.preventDefault();
    const step = cropSize() / 20;
    centerX -= direction[0] * step;
    centerY -= direction[1] * step;
    draw();
  }

  onMount(() => {
    draw();
    dialog.showModal();
  });

  return <dialog ref={dialog} class="dialog avatar-crop" aria-labelledby="avatar-crop-title"
    onClose={() => props.finish(dialog.returnValue === 'save' ? canvas : null)}>
    <form method="dialog" class="stack">
      <h2 id="avatar-crop-title">Кадрирование фото</h2>
      <canvas ref={canvas} width="256" height="256" tabindex="0" role="img" aria-label="Предпросмотр аватарки"
        onPointerDown={startDrag} onPointerMove={drag} onLostPointerCapture={() => { pointer = undefined; }} onKeyDown={moveWithKeys} />
      <p class="small">Перетащите фото или переместите его стрелками на клавиатуре.</p>
      <label class="field">Масштаб
        <input type="range" min="1" max="4" step="0.01" value="1" autofocus
          onInput={event => { zoom = event.currentTarget.valueAsNumber; draw(); }} />
      </label>
      <div class="actions">
        <button class="btn btn-quiet" type="submit" value="cancel">Отмена</button>
        <button class="btn btn-primary" type="submit" value="save">Применить</button>
      </div>
    </form>
  </dialog>;
}

function chooseCrop(image) {
  return new Promise(resolve => {
    const host = document.createElement('div');
    document.body.append(host);
    const dispose = render(() => <AvatarCrop image={image} finish={canvas => {
      dispose();
      host.remove();
      resolve(canvas);
    }} />, host);
  });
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
    let canvas;
    try {
      if (input.isConnected && input.files[0] === file) canvas = await chooseCrop(image);
    } finally {
      image.close();
    }
    if (!canvas || !input.isConnected || input.files[0] !== file) return;
    let value = canvas.toDataURL('image/jpeg', .84);
    if (value.length > 55_000) value = canvas.toDataURL('image/jpeg', .67);
    if (value.length > 55_000) value = canvas.toDataURL('image/jpeg', .5);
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
