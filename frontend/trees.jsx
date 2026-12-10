import { For, Show, createEffect, createSignal, onCleanup, onMount } from 'solid-js';
import { createStore, reconcile } from 'solid-js/store';
import { TreeHomePreview } from './tree-home-preview.jsx';

const statusText = {
  pending: 'На модерации',
  approved: 'Опубликовано',
  rejected: 'Отклонено',
};
const regions = new Intl.DisplayNames(['ru'], { type: 'region', fallback: 'none' });
const countries = ('AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS XK YE YT ZA ZM ZW')
  .split(' ').map(code => [code, regions.of(code) || code])
  .sort((a, b) => a[1].localeCompare(b[1], 'ru'));
const photoUrl = id => '/api/trees/' + id + '/photo';
const homePath = id => '/trees/home?' + new URLSearchParams({ photo: id });
const locationName = photo => photo.city + ', ' + (regions.of(photo.country) || photo.country);
const unknownError = 'Не удалось выполнить действие. Попробуйте ещё раз.';

async function api(path, body) {
  const response = await fetch('/api/trees' + path, {
    method: body === undefined ? 'GET' : 'POST',
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    cache: 'no-store',
  });
  const result = await response.json().catch(() => undefined);
  if (!response.ok) throw new Error(result?.error || unknownError);
  return result;
}

function TreeHeading(props) {
  return <header classList={{ 'page-head': true, wide: props.wide }}>
    <a class="crumb" href={props.back || '/trees'}>{props.back === '/' ? 'На главную' : 'Витрина ёлок'}</a>
    <h1>{props.title}</h1>
    <Show when={props.lead}><p class="lede">{props.lead}</p></Show>
    <Show when={props.actions}><nav class="actions tree-toolbar" aria-label="Витрина ёлок">{props.actions}</nav></Show>
  </header>;
}

function ActionLink(props) {
  return <a class={props.primary ? 'btn btn-primary' : 'btn btn-secondary'} href={props.href}>{props.children}</a>;
}

function HomeLink(props) {
  return <ActionLink href={homePath(props.photo.id)}>
    {props.photo.pinned ? 'Предпросмотр главной' : 'Сделать главной'}
  </ActionLink>;
}

function PhotoLink(props) {
  const label = () => 'Новогодняя ёлка · ' + locationName(props.photo);
  return <a class="tree-photo-link" href={photoUrl(props.photo.id)} target={props.open ? undefined : '_blank'} rel="noopener"
      aria-label={label() + ' · открыть фото'} aria-haspopup={props.open ? 'dialog' : undefined}
      onClick={event => {
        if (!props.open || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        props.open(props.photo);
      }}>
      <img src={photoUrl(props.photo.id)} alt={label()} width={props.photo.width} height={props.photo.height}
        loading="lazy" decoding="async" />
  </a>;
}

function PhotoCard(props) {
  return <article class="tree-photo-card">
    <PhotoLink photo={props.photo} />
    <div class="tree-photo-caption">
      <div>
        <h2>{props.photo.city}</h2>
        <p>{regions.of(props.photo.country) || props.photo.country}</p>
      </div>
      {props.aside}
    </div>
    {props.children}
  </article>;
}

function usePhotoPage(path, initial) {
  const [photos, setPhotos] = createStore({ items: initial?.items || [] });
  const [next, setNext] = createSignal(initial?.next ?? null);
  const [loading, setLoading] = createSignal(!initial);
  const [error, setError] = createSignal('');

  async function load(append = false) {
    if (append && loading()) return;
    setLoading(true);
    setError('');
    try {
      const cursor = append ? (path.includes('?') ? '&' : '?') + 'before=' + next() : '';
      const response = await api(path + cursor);
      setPhotos('items', reconcile(append ? [...photos.items, ...response.items] : response.items));
      setNext(response.next);
    } catch (problem) {
      setError(problem.message);
    } finally {
      setLoading(false);
    }
  }

  onMount(() => load());
  return {
    items: () => photos.items, loading, error, next, load,
    remove: id => setPhotos('items', reconcile(photos.items.filter(photo => photo.id !== id))),
  };
}

function PhotoSkeletons(props) {
  return <div class={props.class} role="status" aria-label="Загружаются фотографии">
    <For each={props.items}>{() => <span class="skeleton skeleton-photo"></span>}</For>
  </div>;
}

function PhotoGrid(props) {
  const page = props.page;
  return <>
    <Show when={page.loading() && !page.items().length}><PhotoSkeletons class="tree-grid" items={[1, 2, 3]} /></Show>
    <Show when={page.error()}><p class="error" role="alert">{page.error()}</p></Show>
    <Show when={!page.error() && !page.loading() && !page.items().length && page.next() === null}>
      <p class="tree-empty">{props.empty}</p>
    </Show>
    <div class="tree-grid" classList={{ 'tree-grid-moderation': props.moderation }}><For each={page.items()}>{props.children}</For></div>
    <Show when={page.next() !== null || page.error()}>
      <div class="tree-pagination">
        <Show when={!page.loading()} fallback={<span class="skeleton skeleton-more" role="status" aria-label="Загружаются фотографии"></span>}>
          <button type="button" class="btn btn-secondary" onClick={() => page.load(page.next() !== null)}>{page.error() ? 'Повторить' : 'Показать ещё'}</button>
        </Show>
      </div>
    </Show>
  </>;
}

function GalleryPhotoDetails(props) {
  const likes = () => props.reaction || props.photo;
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal('');

  async function toggleLike() {
    if (!props.state.account?.email) return props.state.signIn();
    setSaving(true);
    setError('');
    try {
      props.onLike(await api('/' + props.photo.id + '/like', { liked: !likes().liked }));
    } catch (problem) {
      setError(problem.message);
    } finally {
      setSaving(false);
    }
  }

  return <div class="tree-viewer-info">
    <p>{locationName(props.photo)}</p>
    <button type="button" class="tree-like" classList={{ 'tree-liked': likes().liked }} aria-pressed={likes().liked}
      aria-label={'Лайк · ' + likes().likes} disabled={saving()} onClick={toggleLike}>
      <span aria-hidden="true">{likes().liked ? '♥' : '♡'}</span><span>{likes().likes}</span>
    </button>
    <Show when={props.state.account?.tree_moderator}><HomeLink photo={props.photo} /></Show>
    <Show when={error()}><p class="error tree-card-error" role="alert">{error()}</p></Show>
  </div>;
}

export function TreeGallery(props) {
  const page = usePhotoPage('', props.state.galleryPage);
  const [selected, setSelected] = createSignal();
  const [reactions, setReactions] = createStore({});
  let sentinel;
  let viewer;

  createEffect(() => {
    if (page.next() === null || page.loading() || page.error()) return;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) page.load(true);
    }, { rootMargin: '320px' });
    observer.observe(sentinel);
    onCleanup(() => observer.disconnect());
  });

  function openPhoto(photo) {
    setSelected(photo);
    viewer.showModal();
  }

  return <>
    <h1 class="visually-hidden">Витрина ёлок</h1>
    <Show when={page.loading() && !page.items().length}><PhotoSkeletons class="tree-masonry" items={[1, 2, 3, 4, 5, 6]} /></Show>
    <Show when={page.error()}><p class="error" role="alert">{page.error()}</p></Show>
    <Show when={!page.loading() && !page.error() && !page.items().length}><p class="tree-empty">Фотографий пока нет.</p></Show>
    <div class="tree-masonry"><For each={page.items()}>{photo => <PhotoLink photo={photo} open={openPhoto} />}</For></div>
    <div ref={sentinel} class="tree-gallery-end">
      <Show when={page.loading() && page.items().length > 0}><span class="skeleton skeleton-more" role="status" aria-label="Загружаются фотографии"></span></Show>
    </div>
    <a class="tree-add" href="/trees/upload" title="Добавить свою ёлку" aria-label="Добавить свою ёлку"><span aria-hidden="true">+</span></a>
    <dialog ref={viewer} class="tree-viewer" aria-label="Фотография ёлки"
      onClick={event => { if (event.target === viewer) viewer.close(); }}>
      <Show when={selected()} keyed>{photo => <>
        <img src={photoUrl(photo.id)} alt={'Новогодняя ёлка · ' + locationName(photo)} width={photo.width} height={photo.height} />
        <GalleryPhotoDetails photo={photo} state={props.state} reaction={reactions[photo.id]} onLike={value => setReactions(photo.id, value)} />
      </>}</Show>
      <button type="button" class="tree-viewer-close" autofocus aria-label="Закрыть фото" onClick={() => viewer.close()}>×</button>
    </dialog>
  </>;
}

export function MyTrees() {
  const page = usePhotoPage('/mine');
  return <>
    <TreeHeading title="Мои фото ёлок" wide actions={<ActionLink href="/trees/upload" primary>Добавить фото</ActionLink>} />
    <Show when={new URLSearchParams(location.search).has('submitted')}>
      <p class="tree-confirmation" role="status">Фото отправлено на модерацию.</p>
    </Show>
    <PhotoGrid page={page} empty="Вы ещё не добавили ни одной ёлки.">
      {photo => <PhotoCard photo={photo} aside={<span class="tree-status" data-status={photo.status}>{statusText[photo.status]}</span>} />}
    </PhotoGrid>
  </>;
}

async function decodePhoto(file) {
  try {
    return await createImageBitmap(file);
  } catch {
    const data = await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = reject;
      reader.readAsDataURL(file);
    });
    const image = new Image();
    image.src = data;
    await image.decode();
    return image;
  }
}

async function makeJpeg(file) {
  const bitmap = await decodePhoto(file);
  try {
    const scale = Math.min(1, 1600 / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const context = canvas.getContext('2d', { alpha: false });
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL('image/jpeg', .88);
  } finally {
    bitmap.close?.();
  }
}

export function TreeUpload() {
  const [photo, setPhoto] = createSignal('');
  const [locationHint, setLocationHint] = createSignal('');
  const [loading, setLoading] = createSignal(false);
  const [sending, setSending] = createSignal(false);
  const [error, setError] = createSignal('');
  let cityField;
  let countryField;
  let suggested;

  async function selectPhoto(event) {
    const [file] = event.currentTarget.files;
    setPhoto('');
    setLocationHint('');
    setError('');
    if (!file) return;
    if (file.size > 25 * 1024 * 1024) {
      setError('Выберите фото размером до 25 МБ.');
      return;
    }
    if (suggested?.city === cityField.value && suggested.country === countryField.value) {
      cityField.value = countryField.value = '';
    }
    suggested = undefined;
    const originalCity = cityField.value;
    const originalCountry = countryField.value;
    setLoading(true);
    setLocationHint('Ищем место съёмки…');
    const locate = import('./tree-geography.js').then(module => module.locateTree(file)).catch(() => null);
    try {
      setPhoto(await makeJpeg(file));
      const detected = await locate;
      if (detected && !originalCity && !originalCountry && !cityField.value && !countryField.value) {
        cityField.value = detected.city;
        countryField.value = detected.country;
        suggested = detected;
        setLocationHint('Подставили ближайший город по GPS. Проверьте город и страну.');
      } else {
        setLocationHint(detected ? 'Проверьте город и страну перед отправкой.' : 'Место съёмки не определилось. Укажите город и страну.');
      }
    } catch {
      setError('Не удалось открыть фото. Попробуйте выбрать JPEG, PNG или WebP.');
      setLocationHint('');
    } finally {
      setLoading(false);
    }
  }

  async function submit(event) {
    event.preventDefault();
    if (!photo() || loading() || sending()) return;
    const fields = new FormData(event.currentTarget);
    setSending(true);
    setError('');
    try {
      await api('/upload', { photo: photo(), city: fields.get('city'), country: fields.get('country') });
      location.assign('/trees/mine?submitted=1');
    } catch (problem) {
      setError(problem.message);
      setSending(false);
    }
  }

  return <>
    <TreeHeading title="Добавить ёлку" />
    <section class="panel single">
      <form class="stack" onSubmit={submit}>
        <label class="field">Фотография ёлки
          <input type="file" accept="image/*,.heic,.heif" onChange={selectPhoto} disabled={loading() || sending()} required />
        </label>
        <Show when={photo()}><img class="tree-upload-preview" src={photo()} alt="Предпросмотр вашей фотографии" /></Show>
        <div class="two-fields">
          <label class="field">Город<input ref={cityField} name="city" maxlength="80" autocomplete="address-level2" required /></label>
          <label class="field">Страна
            <select ref={countryField} name="country" autocomplete="country" required>
              <option value="">Выберите страну</option>
              <For each={countries}>{([code, label]) => <option value={code}>{label}</option>}</For>
            </select>
          </label>
        </div>
        <p class="small" role="status">{locationHint()}</p>
        <p class="small">После одобрения фото, город и страна появятся в витрине. GPS и остальные метаданные удаляются.</p>
        <Show when={error()}><p class="error" role="alert">{error()}</p></Show>
        <div><button type="submit" class="btn btn-primary" disabled={loading() || sending()}>
          {sending() ? 'Отправляем…' : 'Отправить на модерацию'}
        </button></div>
      </form>
    </section>
  </>;
}

function CropPicker(props) {
  const [corner, setCorner] = createSignal(null);
  const [cursor, setCursor] = createSignal({ x: .5, y: .5 });
  const [hint, setHint] = createSignal('');
  const limit = value => Math.max(0, Math.min(1, value));
  const direction = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

  function choose(point) {
    const start = corner();
    if (!start) {
      setCorner(point);
      setHint('Теперь выберите противоположный угол.');
      return;
    }
    const left = Math.min(start.x, point.x);
    const top = Math.min(start.y, point.y);
    const width = Math.abs(start.x - point.x);
    const height = Math.abs(start.y - point.y);
    if (width < .08 || height < .08) {
      setHint('Выберите область побольше, чтобы в неё поместилась вся ёлка.');
      setCorner(null);
      return;
    }
    const paddedLeft = limit(left - width * .12);
    const paddedTop = limit(top - height * .08);
    props.choose({
      left: paddedLeft,
      top: paddedTop,
      width: limit(left + width * 1.12) - paddedLeft,
      height: limit(top + height * 1.08) - paddedTop,
    });
  }

  function click(event) {
    if (!event.detail) return choose(cursor());
    const rect = event.currentTarget.getBoundingClientRect();
    const point = { x: limit((event.clientX - rect.left) / rect.width), y: limit((event.clientY - rect.top) / rect.height) };
    setCursor(point);
    choose(point);
  }

  function move(event) {
    const step = direction[event.key];
    if (!step) return;
    event.preventDefault();
    setCursor(point => ({ x: limit(point.x + step[0] * .04), y: limit(point.y + step[1] * .04) }));
  }

  const position = point => ({ left: point.x * 100 + '%', top: point.y * 100 + '%' });
  return <div class="tree-crop">
    <p class="small" role="status">{hint() || 'Выберите два противоположных угла области вокруг ёлки.'}</p>
    <button type="button" class="tree-crop-photo" aria-label="Выбрать угол области вокруг ёлки"
      title="Стрелки перемещают указатель, Enter выбирает угол" onClick={click} onKeyDown={move}>
      <img src={props.url} alt="" draggable="false" />
      <span class="tree-crop-cursor" style={position(cursor())} aria-hidden="true"></span>
      <Show when={corner()}>{point => <span class="tree-crop-point" style={position(point())} aria-hidden="true"></span>}</Show>
    </button>
    <div><button type="button" class="btn btn-quiet" onClick={props.cancel}>Отмена</button></div>
  </div>;
}

function ReviewPhoto(props) {
  const [cutout, setCutout] = createSignal(null);
  const [preparing, setPreparing] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [cropping, setCropping] = createSignal(false);
  const [hint, setHint] = createSignal('');
  const [error, setError] = createSignal('');
  const busy = () => preparing() || saving();

  async function prepare(crop) {
    setCropping(false);
    setCutout(null);
    setPreparing(true);
    setHint('');
    setError('');
    try {
      const { segmentTree } = await import('./tree-segmentation.js');
      setCutout(await segmentTree(photoUrl(props.photo.id), crop));
    } catch {
      setHint('Не удалось выделить ёлку. Фото можно опубликовать только в витрине.');
    } finally {
      setPreparing(false);
    }
  }

  async function review(approved, mask) {
    setSaving(true);
    setError('');
    try {
      await api('/' + props.photo.id + '/review', { approved, previous: props.photo.status, mask });
      props.done(props.photo.id);
    } catch (problem) {
      setError(problem.message);
    } finally {
      setSaving(false);
    }
  }

  return <PhotoCard photo={props.photo} aside={<span class="tree-status" data-status={props.photo.status}>{statusText[props.photo.status]}</span>}>
    <div class="tree-review">
      <Show when={cutout()}>{result => <figure class="tree-cutout">
        <img src={result().preview} alt="Ёлка, выделенная на фотографии" />
        <figcaption class="small">Так ёлка будет перекрывать отсчёт на главной.</figcaption>
      </figure>}</Show>
      <Show when={hint()}><p class="small" role="status">{hint()}</p></Show>
      <Show when={error()}><p class="error" role="alert">{error()}</p></Show>
      <Show when={cropping()}>
        <CropPicker url={photoUrl(props.photo.id)} choose={prepare} cancel={() => setCropping(false)} />
      </Show>
      <div class="actions">
        <Show when={props.photo.status === 'approved'}><HomeLink photo={props.photo} /></Show>
        <Show when={props.photo.status !== 'approved'}>
          <Show when={cutout()} fallback={<button type="button" class="btn btn-primary" disabled={busy() || cropping()} onClick={() => prepare()}>
            {preparing() ? 'Выделяем ёлку…' : 'Выделить ёлку'}
          </button>}>
            {result => <button type="button" class="btn btn-primary" disabled={busy() || cropping()}
              onClick={() => review(true, result().mask)}>Одобрить для главной</button>}
          </Show>
          <Show when={(cutout() || hint()) && !cropping()}>
            <button type="button" class="btn btn-quiet" disabled={busy()} onClick={() => setCropping(true)}>Уточнить область</button>
          </Show>
          <button type="button" class="btn btn-secondary" disabled={busy()} onClick={() => review(true)}>Одобрить в витрину</button>
        </Show>
        <Show when={props.photo.status !== 'rejected'}>
          <button type="button" class="btn btn-quiet btn-danger" disabled={busy()} onClick={() => review(false)}>
            {props.photo.status === 'approved' ? 'Снять с публикации' : 'Отклонить'}
          </button>
        </Show>
      </div>
    </div>
  </PhotoCard>;
}

export function ModerateTrees(props) {
  return <Show when={props.state.account?.tree_moderator}
    fallback={<><TreeHeading title="Модерация ёлок" /><p class="single tree-empty">Этот раздел доступен модератору сайта.</p></>}>
    <ReviewQueue />
  </Show>;
}

export function TreeHomeEditor(props) {
  return <div class="tree-home-editor">
    <TreeHeading title="Предпросмотр главной" wide />
    <Show when={props.state.account?.tree_moderator}
      fallback={<p class="tree-empty">Этот раздел доступен модератору сайта.</p>}>
      <HomePhoto />
    </Show>
  </div>;
}

function HomePhoto() {
  const id = new URLSearchParams(location.search).get('photo');
  const path = '/' + id + '/home';
  const [photo, setPhoto] = createSignal(null);
  const [draft, setDraft] = createSignal(null);
  const [preparing, setPreparing] = createSignal(false);
  const [cropping, setCropping] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [rendered, setRendered] = createSignal(false);
  const [previewError, setPreviewError] = createSignal(false);
  const [notice, setNotice] = createSignal('');
  const [hint, setHint] = createSignal('');
  const [error, setError] = createSignal('');
  const busy = () => preparing() || saving();
  const preview = () => draft() ? { ...photo(), focus: draft().focus, foregroundUrl: draft().preview } : photo();

  async function prepare(crop) {
    setCropping(false);
    setPreparing(true);
    setHint('');
    setNotice('');
    try {
      const { segmentTree } = await import('./tree-segmentation.js');
      const prepared = await segmentTree(photoUrl(id), crop);
      setRendered(false);
      setDraft(prepared);
    } catch {
      setHint('Силуэт выделить не удалось. Можно уточнить область ёлки или закрепить фото в текущем виде.');
    } finally {
      setPreparing(false);
    }
  }

  onMount(async () => {
    if (!/^[0-9a-f-]{36}$/.test(id || '')) {
      setError('Выберите опубликованное фото в витрине.');
      return;
    }
    try {
      const saved = await api(path);
      setPhoto(saved);
      if (saved.focus === null) prepare();
    } catch (problem) {
      setError(problem.message);
    }
  });

  async function save(pinned) {
    setSaving(true);
    setNotice('');
    setError('');
    try {
      const saved = await api(path, { pinned, mask: pinned ? draft()?.mask : undefined });
      setDraft(null);
      setPhoto(saved);
      setNotice(pinned ? 'Ёлка закреплена на главной.' : 'Смена ёлок на главной включена.');
    } catch (problem) {
      setError(problem.message);
    } finally {
      setSaving(false);
    }
  }

  return <>
    <Show when={error()}><p class="error" role="alert">{error()}</p></Show>
    <Show when={photo()} fallback={<Show when={!error()}><PhotoSkeletons class="tree-grid" items={[1]} /></Show>}>
      <div class="tree-home-actions">
        <div>
          <strong>{locationName(photo())}</strong>
          <Show when={photo().pinned}><p class="tree-status" data-status="approved">Закреплена на главной</p></Show>
        </div>
        <div class="actions">
          <Show when={!photo().pinned || draft()}>
            <button type="button" class="btn btn-primary" disabled={busy() || cropping() || !rendered()} onClick={() => save(true)}>
              {photo().pinned ? 'Обновить на главной' : 'Сделать главной'}
            </button>
          </Show>
          <Show when={photo().pinned}>
            <button type="button" class="btn btn-secondary" disabled={busy()} onClick={() => save(false)}>Вернуть смену ёлок</button>
            <a class="btn btn-quiet" href="/" target="_blank" rel="noopener">Открыть главную</a>
          </Show>
          <Show when={!cropping()}>
            <button type="button" class="btn btn-quiet" disabled={busy()} onClick={() => setCropping(true)}>Уточнить область</button>
          </Show>
        </div>
      </div>
      <Show when={preparing()}><p class="tree-preview-status" role="status">Выделяем ёлку на фото…</p></Show>
      <Show when={hint()}><p class="tree-preview-status" role="status">{hint()}</p></Show>
      <Show when={notice()}><p class="tree-confirmation" role="status">{notice()}</p></Show>
      <Show when={previewError()}><p class="error" role="alert">Предпросмотр не загрузился. Обновите страницу и попробуйте ещё раз.</p></Show>
      <Show when={cropping()}>
        <div class="tree-preview-crop"><CropPicker url={photoUrl(id)} choose={prepare} cancel={() => setCropping(false)} /></div>
      </Show>
      <TreeHomePreview tree={preview()} onLoading={() => { setRendered(false); setPreviewError(false); }}
        onResult={ok => { setRendered(ok); setPreviewError(!ok); }} />
    </Show>
  </>;
}

function ReviewQueue() {
  const requested = new URLSearchParams(location.search).get('status');
  const status = Object.hasOwn(statusText, requested) ? requested : 'pending';
  const page = usePhotoPage('/moderation?status=' + status);
  const [notice, setNotice] = createSignal('');

  function onReviewed(id) {
    page.remove(id);
    setNotice('Решение сохранено.');
  }

  return <>
    <TreeHeading title="Модерация ёлок" wide actions={<For each={Object.entries(statusText)}>{([value, label]) =>
      <a class={'btn ' + (value === status ? 'btn-primary' : 'btn-secondary')} aria-current={value === status ? 'page' : undefined}
        href={'/trees/moderation?status=' + value}>{label}</a>
    }</For>} />
    <Show when={notice()}><p class="tree-confirmation" role="status">{notice()}</p></Show>
    <PhotoGrid page={page} empty="В этом разделе пока нет фотографий." moderation>
      {photo => <ReviewPhoto photo={photo} done={onReviewed} />}
    </PhotoGrid>
  </>;
}
