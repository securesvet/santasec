import { init as motion } from './assets/taste/motion/motion.js';
import { mountAll } from './assets/taste/moments/moments.js';
import { startHero } from './hero.js';

const home = document.querySelector('#home');
const app = document.querySelector('#app');
const toast = document.querySelector('#toast');
const gamesKey = 'santasec-games';
let route = {};
let data;
let tab = 'players';
let editId = null;
let quick = { names: [], rules: [], circle: false, draft: '' };
let shownPairs = null;
let proposed = null;
let activeChat = '';
let generation = 0;
let toastTimer;
let chatLoading = false;

const e = (value = '') => String(value ?? '').replace(/[&<>"']/g, char => ({
  '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
})[char]);
const checked = value => value ? ' checked' : '';
const selected = value => value ? ' selected' : '';
const empty = text => `<p class="small">${e(text)}</p>`;
const piece = (title, body, className = '') => `<section class="panel stack ${className}"><h2>${e(title)}</h2>${body}</section>`;
const button = (text, action, style = 'secondary', value = '') =>
  `<button type="button" class="btn btn-${style}" data-action="${action}" data-value="${e(value)}">${e(text)}</button>`;
const link = (text, href, style = 'secondary') => `<a class="btn btn-${style}" href="${e(href)}">${e(text)}</a>`;
const submit = text => `<button class="btn btn-primary" type="submit">${e(text)}</button>`;
const form = (action, contents) => `<form class="stack" data-submit="${action}">${contents}<p class="error" role="alert" hidden></p></form>`;
const input = (label, name, value = '', options = '') => `<label class="field">${e(label)}<input name="${name}" value="${e(value)}" ${options}></label>`;
const area = (label, name, value = '', options = '') => `<label class="field">${e(label)}<textarea name="${name}" ${options}>${e(value)}</textarea></label>`;
const check = (label, name, value) => `<label class="check"><input type="checkbox" name="${name}"${checked(value)}>${e(label)}</label>`;
const url = (role, token) => `/#/${role}/${token}`;
const fullUrl = hash => new URL(hash, location.href).href;
const errorText = error => error.message || 'Не удалось выполнить действие.';

function linkedText(text) {
  return String(text).split(/(https?:\/\/[^\s<>"']+)/g).map((part, index) => {
    if (index % 2 === 0) return e(part);
    try {
      const url = new URL(part);
      return `<a class="text-link" href="${e(url.href)}" target="_blank" rel="noopener noreferrer">${e(part)}</a>`;
    } catch { return e(part); }
  }).join('');
}

function heading(title, lead = '', label = 'На главную', wide = false) {
  return `<header class="page-head${wide ? ' wide' : ''}"><a class="crumb" href="/">${e(label)}</a><h1>${e(title)}</h1>${lead ? `<p class="lede">${e(lead)}</p>` : ''}</header>`;
}

function notify(message) {
  clearTimeout(toastTimer);
  toast.textContent = message;
  toast.hidden = false;
  toastTimer = setTimeout(() => { toast.hidden = true; }, 3500);
}

async function request(path, payload, token = route.token) {
  const active = generation;
  const headers = token ? { Authorization: 'Bearer ' + token } : {};
  if (payload) headers['Content-Type'] = 'application/json';
  const response = await fetch('/api/' + path, {
    method: payload ? 'POST' : 'GET', headers,
    body: payload ? JSON.stringify(payload) : undefined,
    cache: 'no-store',
  });
  const result = await response.json().catch(() => ({}));
  if (active !== generation) throw new DOMException('Страница изменилась', 'AbortError');
  if (!response.ok) throw new Error(result.error || 'Сервер не смог обработать запрос. Проверьте поля и попробуйте ещё раз.');
  return result;
}

const action = (op, payload = {}) => request('action', { op, ...payload });

function getSaved() {
  try {
    const saved = JSON.parse(localStorage.getItem(gamesKey) || '[]');
    return Array.isArray(saved) ? saved : [];
  } catch { return []; }
}

function remember(title, role = route.name, token = route.token) {
  const href = url(role, token);
  const items = getSaved().filter(item => item.href !== href);
  try { localStorage.setItem(gamesKey, JSON.stringify([{ href, title, role }, ...items].slice(0, 40))); }
  catch { /* The same game stays available with its link. */ }
}

function forget(href) {
  try { localStorage.setItem(gamesKey, JSON.stringify(getSaved().filter(item => item.href !== href))); }
  catch { /* A browser may disable local storage. */ }
}

function onHome(hash, initial) {
  home.hidden = false;
  app.hidden = true;
  document.body.classList.remove('in-app');
  document.title = 'Тайный Санта';
  requestAnimationFrame(() => {
    const anchor = ['#how', '#faq', '#content'].includes(hash) && document.getElementById(hash.slice(1));
    if (anchor) {
      anchor.scrollIntoView();
      if (hash === '#content') anchor.focus({ preventScroll: true });
    } else if (!initial) window.scrollTo(0, 0);
  });
}

async function navigate(initial = false) {
  const current = ++generation;
  const [name, token] = location.hash.startsWith('#/') ? location.hash.slice(2).split('/') : [location.pathname.slice(1)];
  route = { name, token };
  data = null;
  tab = 'players';
  editId = null;
  shownPairs = proposed = null;
  activeChat = '';
  if (!name) return onHome(location.hash, initial);

  home.hidden = true;
  app.hidden = false;
  document.body.classList.add('in-app');
  window.scrollTo(0, 0);
  if (!initial) app.focus({ preventScroll: true });

  if (['manage', 'play', 'join', 'results'].includes(name)) {
    app.innerHTML = heading('Загружаем игру…');
    try {
      const loaded = name === 'play'
        ? await request('action', { op: 'visit' }, token) : await request('game', null, token);
      if (generation !== current) return;
      const expected = { manage: 'owner', join: 'count', play: 'card', results: 'title' }[name];
      if (!(expected in loaded)) throw new Error('Проверьте ссылку или попросите новую у организатора.');
      data = loaded;
      if (['manage', 'play'].includes(name)) remember(loaded.settings.title);
    } catch (error) {
      if (generation === current) {
        app.innerHTML = heading('Игра недоступна', errorText(error)) + `<div class="single">${link('Открыть мои игры', '/games')}</div>`;
      }
      return;
    }
  }
  render();
}

function render() {
  const pages = {
    create: createPage, quick: quickPage, games: savedPage, manage: managePage,
    play: playPage, join: joinPage, results: resultsPage, privacy: privacyPage,
  };
  const page = pages[route.name];
  app.innerHTML = page ? page() : heading('Страница не найдена');
  const title = app.querySelector('h1')?.textContent;
  document.title = title ? title + ' · Тайный Санта' : 'Тайный Санта';
  if (app.querySelector('#chat-log')) loadChat();
}

function settingsFields(settings = {}) {
  const budget = input('Бюджет подарка', 'budget', settings.budget, 'maxlength="70" placeholder="Например, до 1 500 ₽"');
  const date = input('Дата обмена', 'date', settings.date, 'type="date"');
  return `${input('Название игры', 'title', settings.title, 'maxlength="90" required placeholder="Например, Зимний обмен"')}
    <div class="two-fields">${budget}${date}</div>
    ${area('Правила обмена', 'rules', settings.rules, 'maxlength="2000" placeholder="Где и когда вручим подарки?"')}
    <details class="line-section"><summary>Дополнительные настройки</summary>
      ${check('Запрашивать адрес для доставки', 'address', settings.address)}
      ${check('Круговая жеребьёвка', 'circle', settings.circle)}
      <p class="small">В круговой жеребьёвке все участники образуют одну цепочку подарков.</p>
      ${area('Вопросы для анкеты · до 10, по одному в строке', 'questions', (settings.questions || []).join('\n'), 'maxlength="1810"')}
    </details>`;
}

function readSettings(fields) {
  return {
    title: fields.get('title'), budget: fields.get('budget'), date: fields.get('date'),
    rules: fields.get('rules'), address: fields.has('address'), circle: fields.has('circle'),
    questions: fields.get('questions').split('\n').map(s => s.trim()).filter(Boolean),
  };
}

function createPage() {
  return heading('Создать игру', 'Настройте обмен и отправьте участникам приглашение.') +
    `<div class="single panel">${form('create', settingsFields() + '<div>' + submit('Создать игру') + '</div>')}</div>`;
}

function quickPage() {
  const exclusion = quick.names.length >= 2 ? `
    <section class="panel stack">
      <h2>Исключения</h2>
      <p class="small">Укажите участников, которые не могут дарить друг другу.</p>
      ${exclusionRows(quick.rules, quick.names.map((name, i) => ({ id: i + 1, card: { name } })))}
      ${form('quick-rule', ruleFields(quick.names.map((name, i) => ({ id: i + 1, card: { name } }))))}
    </section>
    ${piece('Результаты', form('quick-draw', check('Круговая жеребьёвка', 'circle', quick.circle) +
      '<p class="small">После жеребьёвки вы получите личные ссылки для всех участников.</p><div>' + submit('Провести жеребьёвку') + '</div>'))}` : '';
  return heading('Быстрая жеребьёвка', 'Добавьте имена и распределите подарки. У каждого будет личная ссылка.') +
    `<div class="single stack">
      ${piece('Участники', form('quick-names', area('Имена · через запятую или новую строку', 'names', quick.draft,
        'required maxlength="14500" rows="5" placeholder="Маша, Антон, Саша"') +
        `<div class="actions">${submit('Применить список')}${quick.names.length ? `<span class="small">Участников добавлено: ${quick.names.length}</span>` : ''}</div>`))}
      ${exclusion}
    </div>`;
}

function savedPage() {
  const saved = getSaved().filter(item => /^\/?#\/(manage|play)\/[a-f0-9-]+$/i.test(item.href))
    .map(item => ({ ...item, href: item.href.startsWith('/') ? item.href : '/' + item.href }));
  return heading('Мои игры', 'Здесь хранятся ссылки на игры, которые вы открывали в этом браузере.') +
    `<div class="panel single stack">${saved.length ? `<ul class="roster">${saved.map(item => `<li class="player-row">
      <div><strong>${e(item.title)}</strong><p class="small">${item.role === 'manage' ? 'Организатор' : 'Участник'}</p></div>
      <div class="actions">${link('Открыть', item.href)}${button('Убрать из списка', 'forget', 'quiet', item.href)}</div></li>`).join('')}</ul>`
      : '<p>Здесь появятся созданные вами игры и открытые приглашения.</p><div>' + link('Создать игру', '/create', 'primary') + '</div>'}</div>`;
}

function formatDate(value) {
  if (!value) return '';
  const date = new Date(value + 'T12:00:00');
  return Number.isNaN(date.valueOf()) ? value : date.toLocaleDateString('ru-RU', { day: 'numeric', month: 'long', year: 'numeric' });
}

function gameInfo(settings) {
  return `<div class="stack">
    ${settings.budget ? `<p><strong>Бюджет</strong>  ${e(settings.budget)}</p>` : ''}
    ${settings.date ? `<p><strong>Дата обмена</strong>  ${e(formatDate(settings.date))}</p>` : ''}
    ${settings.rules ? `<p class="card-text">${e(settings.rules)}</p>` : ''}
  </div>`;
}

function cardFields(settings, card = {}, email = '', small = false) {
  return input('Имя или никнейм', 'name', card.name, 'maxlength="70" required') +
    (small ? '' : area('Пожелания', 'wishes', card.wishes, 'maxlength="2000" placeholder="Что вас порадует? Можно добавить ссылки."') +
      (settings.address ? area('Адрес доставки · виден организатору и вашему Санте', 'address', card.address, 'maxlength="600"') : '') +
      (settings.questions || []).map((question, i) => area(question, 'q' + i, card.answers?.[i], 'maxlength="500"')).join('')) +
    input('Email · по желанию', 'email', email, 'type="email" maxlength="254"');
}

function readCard(fields, settings) {
  return { name: fields.get('name'), wishes: fields.get('wishes') || '', address: fields.get('address') || '',
    email: fields.get('email') || '', answers: (settings.questions || []).map((_, i) => fields.get('q' + i) || '') };
}

function joinPage() {
  return heading(data.settings.title, 'Приглашение в игру «Тайный Санта»') +
    `<div class="single stack">${(data.settings.date || data.settings.rules || data.settings.budget) ? piece('Условия обмена', gameInfo(data.settings)) : ''}
      ${data.drawn ? piece('Жеребьёвка уже состоялась', '<p>Попросите организатора добавить карточку и отправить вам личную ссылку.</p>')
        : piece('Ваша анкета', form('join', cardFields(data.settings) + '<div>' + submit('Присоединиться') + '</div>'))}
    </div>`;
}

function playPage() {
  const { card, settings, recipient, drawn, sent, received, quick } = data;
  const playerHeader = heading(settings.title, quick ? 'Личный результат жеребьёвки' : 'Карточка участника · ' + card.name, 'На главную', !quick);
  const outcome = piece('Ваш подопечный', recipient
    ? `<h3>${e(recipient.name)}</h3>
      ${recipient.wishes ? `<div><strong>Пожелания</strong><p class="card-text">${linkedText(recipient.wishes)}</p></div>` : ''}
      ${recipient.address ? `<div><strong>Адрес доставки</strong><p class="card-text">${e(recipient.address)}</p></div>` : ''}
      ${(settings.questions || []).map((question, i) => recipient.answers?.[i]
        ? `<div><strong>${e(question)}</strong><p class="card-text">${e(recipient.answers[i])}</p></div>` : '').join('')}`
    : drawn ? `<p>Жеребьёвка состоялась. Откройте карточку, чтобы узнать, кому готовить подарок.</p><div>${button('Узнать имя', 'reveal', 'primary')}</div>`
      : '<p>Результат появится здесь после жеребьёвки.</p><div>' + button('Проверить статус', 'refresh') + '</div>');
  const personal = piece('Моя анкета', form('card', cardFields(settings, card, data.email) +
    '<div class="actions">' + submit('Сохранить анкету') + button('Покинуть игру', 'remove-self', 'danger') + '</div>'));
  const saveLink = `<div>${button('Скопировать личную ссылку', 'copy', 'quiet', url('play', route.token))}</div>`;
  if (quick) return playerHeader + `<div class="single stack">${outcome}${saveLink}</div>`;
  const status = drawn ? piece('Статус подарков', form('status',
    check('Я отправил(а) подарок', 'sent', sent) + check('Я получил(а) подарок', 'received', received) +
    '<div>' + submit('Сохранить статусы') + '</div>')) : '';
  return playerHeader + `<div class="columns"><div class="stack">
    ${outcome}${status}${chatBox('play')}
  </div><div class="stack">
    ${(settings.date || settings.rules || settings.budget) ? piece('Условия обмена', gameInfo(settings)) : ''}
    ${personal}${saveLink}
  </div></div>`;
}

function resultsPage() {
  return heading(data.title, 'Откройте своё имя, чтобы узнать, кому готовить подарок.') +
    `<div class="single stack">${piece('Выберите своё имя',
      '<p class="notice">У всех, кто получил общую ссылку, есть доступ к этому списку. Чтобы сохранить сюрприз, открывайте только свой результат.</p>' +
      form('shared-result', '<label class="field">Ваше имя<select name="player" required><option value="">Выберите имя</option>' +
      data.players.map(p => `<option value="${p.id}">${e(p.name)}</option>`).join('') +
      '</select></label><div>' + submit('Узнать имя') + '</div><p class="notice" id="shared-answer" hidden></p>'))}</div>`;
}

function privacyPage() {
  return heading('Приватность') + `<div class="panel single stack">
    <p>Для участия достаточно имени или никнейма. Email можно указать для получения личной ссылки по почте. Адрес доставки видят ваш Тайный Санта и организаторы игры, если опция включена.</p>
    <p>Личные ссылки открывают карточку или управление игрой. Храните их в надёжном месте и отправляйте только тому, кому они предназначены. В быстрой жеребьёвке общая ссылка даёт доступ к результатам по всем именам.</p>
    <p>Список недавно открытых игр хранится в браузере. Рекламные сценарии и системы аналитики на сайте отсутствуют.</p>
  </div>`;
}

function copyButton(label, href) { return button(label, 'copy', 'secondary', href); }

function playerRows() {
  const { players, quick, mail } = data;
  if (!players.length) return empty('Поделитесь приглашением или добавьте участника вручную.');
  return `<ul class="roster">${players.map(p => `<li class="player-row">
      <div><strong>${e(p.card.name)}</strong>${quick ? '' :
        `<p class="small">${p.joined ? '<span class="stat-tag">В игре</span>' : 'Ожидает входа '}
          ${p.revealed ? '<span class="stat-tag">Открыл результат</span>' : ''}
          ${p.sent ? '<span class="stat-tag">Отправил</span>' : ''}
          ${p.received ? '<span class="stat-tag">Получил</span>' : ''}</p>`}</div>
      <div class="actions">
        ${copyButton('Копировать ссылку', url('play', p.token))}
        ${mail && p.email ? button('Отправить письмо', 'mail', 'quiet', p.id) : ''}
        ${mail && quick ? button(p.email ? 'Изменить email' : 'Указать email', 'edit-player', 'quiet', p.id) : ''}
        ${quick ? '' : button('Анкета', 'edit-player', 'quiet', p.id)}
      </div>
    </li>`).join('')}</ul>`;
}

function ruleFields(players) {
  const options = players.map(p => `<option value="${p.id}">${e(p.card.name)}</option>`).join('');
  return `<div class="two-fields">
    <label class="field">Даритель<select required name="from"><option value="">Выберите имя</option>${options}</select></label>
    <label class="field">Подопечный<select required name="to"><option value="">Выберите имя</option>${options}</select></label>
  </div>${check('Взаимное исключение', 'both', true)}<div>${submit('Добавить исключение')}</div>`;
}

function exclusionRows(rules, players) {
  if (!rules.length) return '';
  const name = id => players.find(p => p.id === id)?.card.name;
  return `<ul class="rules-list">${rules.map(([from, to], i) => `<li class="player-row">
    <span>${e(name(from))} не дарит ${e(name(to))}</span>${button('Убрать', 'remove-rule', 'quiet', i)}
  </li>`).join('')}</ul>`;
}

function pairsList(pairs) {
  const name = id => data.players.find(p => p.id === Number(id))?.card.name ?? '';
  const entries = Object.entries(pairs || {});
  return entries.length ? `<ol class="pairs-list">${entries.map(([a, b]) =>
    `<li>${e(name(a))} готовит подарок для <strong>${e(name(b))}</strong></li>`).join('')}</ol>`
    : empty('Опубликованных пар пока нет.');
}

function drawPanel() {
  const options = (giver, assigned) => data.players.filter(p => p.id !== giver)
    .map(p => `<option value="${p.id}"${selected(p.id === assigned)}>${e(p.card.name)}</option>`).join('');
  const drawButton = !data.drawn
    ? button('Провести жеребьёвку', 'draw', 'primary')
    : `<div class="actions">${button(shownPairs ? 'Скрыть пары' : 'Показать пары', 'show-pairs')}
       ${data.pending ? button('Распределить новых', 'late', 'primary') : ''}
       ${button('Сбросить результаты', 'reset', 'danger')}</div>`;
  const manual = data.players.length < 2 ? '' : `<details class="line-section"${proposed ? ' open' : ''}>
    <summary>Ручные назначения и предпросмотр</summary>
    ${form('preview', data.players.map(p => `<label class="field">${e(p.card.name)}
      <select name="pin-${p.id}"><option value="">Назначить случайно</option>${options(p.id, proposed?.[p.id])}</select>
    </label>`).join('') + '<div class="actions">' + submit('Заполнить пары') +
    (proposed ? button('Опубликовать эти пары', 'publish-preview', 'secondary') : '') + '</div>')}
    ${proposed ? `<div class="stack"><h3>Предпросмотр</h3>${pairsList(proposed)}</div>` : ''}
  </details>`;
  return [
    piece('Жеребьёвка', `<p>${data.drawn ? 'Результаты опубликованы.' : 'Участники узнают подопечных по личным ссылкам.'}
      ${data.pending ? ` Участников без пары: ${data.pending}.` : ''}</p>
      <div>${drawButton}</div>${shownPairs ? pairsList(shownPairs) : ''}${manual}`),
    piece('Исключения', '<p class="small">Добавьте ограничения до жеребьёвки. Они будут действовать и при ручном назначении.</p>' +
      exclusionRows(data.rules, data.players) + (data.players.length > 1 ? form('rule', ruleFields(data.players))
        : empty('Добавьте участников, чтобы настроить исключения.'))),
  ].join('');
}

function historyPanel() {
  return piece('История игры', `<ul class="event-list">${data.events.map(event => `<li>
    <span class="history-label">${e(event.text)}</span><time class="small" datetime="${new Date(event.at * 1000).toISOString()}">${e(stamp(event.at))}</time>
  </li>`).join('')}</ul>`);
}

function managePage() {
  if (data.quick) {
    const editor = data.players.find(p => p.id === editId);
    const emailEditor = editor ? piece('Email · ' + editor.card.name, form('quick-email',
      input('Email для результата', 'email', editor.email, 'type="email" maxlength="254"') +
      '<div class="actions">' + submit('Сохранить email') + button('Закрыть', 'edit-player', 'quiet') + '</div>'), 'edit-panel') : '';
    return heading(data.settings.title, 'Жеребьёвка готова. Отправьте каждому участнику его личную ссылку.', 'На главную', true) +
      `<div class="columns"><div class="stack">${emailEditor}${piece('Личные ссылки', playerRows())}</div><div class="stack">
      ${piece('Раздать результаты', `<p class="small">Общая ссылка открывает список имён, по которому можно посмотреть любой результат.</p>
        <div>${copyButton('Скопировать общую ссылку', url('results', data.results))}</div>
        <div>${button(shownPairs ? 'Скрыть пары' : 'Показать пары', 'show-pairs', 'quiet')}</div>${shownPairs ? pairsList(shownPairs) : ''}`)}
      ${piece('Доступ организатора', '<div>' + copyButton('Скопировать ссылку управления', url('manage', route.token)) + '</div>')}
      </div></div>`;
  }

  const nav = [['players', 'Участники'], ['draw', 'Жеребьёвка'], ['chat', 'Чат'], ['settings', 'Настройки'], ['history', 'История']];
  const bar = `<nav class="tabs" aria-label="Управление игрой">${nav.map(([key, title]) =>
    `<button type="button" class="btn btn-${tab === key ? 'primary' : 'quiet'}" data-action="tab" data-value="${key}" aria-pressed="${tab === key}">${title}</button>`).join('')}</nav>`;
  const invitation = piece('Приглашение',
    `<p>По общей ссылке можно присоединиться до жеребьёвки и заполнить анкету.</p>
     <div>${copyButton('Скопировать приглашение', url('join', data.lobby))}</div>`);
  let contents;
  if (tab === 'draw') contents = drawPanel();
  if (tab === 'chat') contents = chatBox('manage');
  if (tab === 'settings') {
    const access = `<p class="small">Сохраните ссылку для управления с другого устройства.</p>
      <div>${copyButton('Скопировать ссылку управления', url('manage', route.token))}</div>
      ${data.owner ? '<h3>Соорганизаторы</h3>' + data.cohosts.map((key, index) =>
        `<div class="actions">${copyButton('Ссылка соорганизатора ' + (index + 1), url('manage', key))}
          ${button('Отозвать', 'remove-cohost', 'danger', key)}</div>`).join('') +
        '<div>' + button('Добавить соорганизатора', 'cohost') + '</div>' : ''}`;
    contents = piece('Настройки игры', form('settings', settingsFields(data.settings) + '<div>' + submit('Сохранить настройки') + '</div>')) +
      piece('Доступ организатора', access);
  }
  if (tab === 'history') contents = historyPanel();
  if (tab === 'players') {
    const editor = data.players.find(p => p.id === editId);
    contents = piece('Участники · ' + data.players.length, playerRows()) +
      (editor ? piece('Анкета · ' + editor.card.name, form('edit-player',
        cardFields(data.settings, editor.card, editor.email) + '<div class="actions">' +
        submit('Сохранить анкету') + button('Закрыть анкету', 'edit-player', 'quiet', '') +
        button('Удалить участника', 'remove-player', 'danger', editor.id) + '</div>'), 'edit-panel') : '') +
      piece('Добавить участника', form('add', cardFields(data.settings, {}, '', true) + '<div>' + submit('Добавить карточку') + '</div>'));
  }
  return heading(data.settings.title, data.drawn ? 'Жеребьёвка состоялась' : 'Набор участников', 'На главную', true) + bar +
    `<div class="columns"><div class="stack">${contents}</div><aside class="stack">${invitation}
    ${piece('Условия обмена', gameInfo(data.settings) +
    `<div>${button(tab === 'settings' ? 'К участникам' : 'Изменить настройки', 'tab', 'quiet', tab === 'settings' ? 'players' : 'settings')}</div>`)}
    </aside></div>`;
}

function chatBox(role) {
  const manager = role === 'manage';
  const options = [['group', 'Общий чат']];
  if (!manager) {
    options.push(['host', 'Организатор']);
    if (data.drawn) options.push(['recipient', 'Мой подопечный'], ['santa', 'Мой Тайный Санта']);
  }
  if (manager) for (const p of data.players) options.push(['host:' + p.id, 'Личное сообщение · ' + p.card.name]);
  if (!options.some(([value]) => value === activeChat)) activeChat = options[0][0];
  return piece('Чат', `<label class="field">Переписка<select id="chat-channel">
    ${options.map(([value, name]) => `<option value="${value}"${selected(value === activeChat)}>${e(name)}</option>`).join('')}
    </select></label><div id="chat-log" class="chat-log" role="log">${empty('Загружаем сообщения…')}</div>
    ${form('chat', area('Сообщение', 'message', '', 'required maxlength="3000" rows="2"') +
      '<div>' + submit('Отправить') + '</div>')}`);
}

function stamp(timestamp) {
  return new Date(timestamp * 1000).toLocaleString('ru-RU', {
    day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit',
  });
}

function chatParams() {
  const [channel, id] = activeChat.split(':');
  return { channel, target: id ? Number(id) : null };
}

let chatSnapshot = '';
function showChat(messages) {
  const log = document.getElementById('chat-log');
  if (!log) return;
  const html = messages.length ? messages.map(m => `<article class="chat-message${m.mine ? ' mine' : ''}">
    <p class="small"><strong>${e(m.mine ? 'Вы' : m.label)}</strong> · ${e(stamp(m.at))}</p><p>${e(m.text)}</p>
  </article>`).join('') : empty('Сообщений пока нет.');
  if (chatSnapshot === html && !log.textContent.includes('Загружаем сообщения')) return;
  chatSnapshot = html;
  log.innerHTML = html;
  log.scrollTop = log.scrollHeight;
}

async function loadChat() {
  const log = document.getElementById('chat-log');
  if (!log || chatLoading || document.hidden) return;
  const current = activeChat;
  const currentRoute = generation;
  chatLoading = true;
  try {
    const messages = await action('chat', chatParams());
    if (current === activeChat && currentRoute === generation) showChat(messages);
  } catch (error) {
    if (current === activeChat && currentRoute === generation) log.textContent = errorText(error);
  } finally { chatLoading = false; }
}

function confirmAction(title, text, label) {
  return new Promise(resolve => {
    const dialog = document.createElement('dialog');
    dialog.className = 'dialog';
    dialog.innerHTML = `<form method="dialog" class="stack"><h2>${e(title)}</h2><p>${e(text)}</p>
      <div class="actions"><button value="cancel" class="btn btn-secondary" autofocus>Отмена</button>
      <button value="confirm" class="btn btn-primary">${e(label)}</button></div></form>`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => { const accepted = dialog.returnValue === 'confirm'; dialog.remove(); resolve(accepted); });
    dialog.showModal();
  });
}

async function copy(href) {
  const text = fullUrl(href);
  try { await navigator.clipboard.writeText(text); }
  catch {
    const field = document.createElement('textarea');
    field.value = text;
    field.setAttribute('readonly', '');
    Object.assign(field.style, { position: 'fixed', inset: '0 auto auto 0', opacity: '0' });
    document.body.append(field);
    field.select();
    const copied = document.execCommand('copy');
    field.remove();
    if (!copied) throw new Error('Копирование недоступно в браузере.');
  }
  notify('Ссылка скопирована');
}

function fresh(updated, message) {
  data = updated;
  if (route.name === 'manage') remember(data.settings.title);
  render();
  if (message) notify(message);
}

function addRule(fields, current) {
  const from = Number(fields.get('from'));
  const to = Number(fields.get('to'));
  if (!from || !to || from === to) throw new Error('Выберите двух разных участников.');
  const newRules = [...current, [from, to], ...(fields.has('both') ? [[to, from]] : [])];
  return [...new Map(newRules.map(pair => [pair.join(':'), pair])).values()];
}

function quickNames(value) {
  const names = value.split(/[,\n]+/).map(s => s.trim()).filter(Boolean);
  if (names.length < 2 || names.length > 200) throw new Error('Введите от 2 до 200 имён.');
  if (names.some(name => [...name].length > 70)) throw new Error('Имя должно быть короче 71 символа.');
  return names;
}

async function handleSubmit(form, fields) {
  const type = form.dataset.submit;
  const settings = data?.settings;
  switch (type) {
    case 'create': {
      const game = await request('games', { settings: readSettings(fields) });
      location.assign(url('manage', game.token));
      break;
    }
    case 'quick-names': {
      const names = quickNames(fields.get('names'));
      const same = quick.names.length === names.length && quick.names.every((name, i) => name === names[i]);
      quick = { ...quick, names, draft: fields.get('names'), rules: same ? quick.rules : [] };
      render();
      break;
    }
    case 'quick-rule':
      quick.rules = addRule(fields, quick.rules);
      render();
      break;
    case 'quick-draw': {
      const draft = app.querySelector('[name="names"]')?.value;
      if (draft !== quick.draft) throw new Error('Примените изменения в списке имён перед жеребьёвкой.');
      quick.circle = fields.has('circle');
      const game = await request('games', {
        quick: true, settings: { title: 'Быстрая жеребьёвка', circle: quick.circle },
        players: quick.names.map(name => ({ name })), rules: quick.rules,
      });
      quick = { names: [], rules: [], circle: false, draft: '' };
      location.assign(url('manage', game.token));
      break;
    }
    case 'join': {
      const joined = await action('join', { card: readCard(fields, settings) });
      location.assign(url('play', joined.token));
      break;
    }
    case 'quick-email': {
      const updated = await action('set_email', { id: editId, email: fields.get('email') });
      editId = null;
      fresh(updated, 'Email сохранён');
      break;
    }
    case 'add':
      fresh(await action('add', { card: readCard(fields, { questions: [] }) }), 'Карточка добавлена');
      break;
    case 'card':
    case 'edit-player':
      fresh(await action('edit_card', { card: readCard(fields, settings), id: editId }), 'Анкета сохранена');
      break;
    case 'settings':
      shownPairs = proposed = null;
      fresh(await action('settings', { settings: readSettings(fields) }), 'Настройки сохранены');
      break;
    case 'rule':
      shownPairs = proposed = null;
      fresh(await action('exclusions', { rules: addRule(fields, data.rules) }), 'Исключение добавлено');
      break;
    case 'preview': {
      const pins = Object.fromEntries([...fields].filter(([key, value]) => key.startsWith('pin-') && value)
        .map(([key, value]) => [key.slice(4), Number(value)]));
      proposed = (await action('draw_preview', { pins })).pairs;
      render();
      break;
    }
    case 'status':
      fresh(await action('status', { sent: fields.has('sent'), received: fields.has('received') }), 'Статусы сохранены');
      break;
    case 'shared-result': {
      const result = await action('shared_result', { id: Number(fields.get('player')) });
      const output = document.getElementById('shared-answer');
      output.textContent = 'Ваш подопечный — ' + result.name;
      output.hidden = false;
      break;
    }
    case 'chat': {
      const channel = activeChat;
      const result = await action('chat', { ...chatParams(), text: fields.get('message') });
      form.reset();
      if (channel === activeChat) showChat(result);
      break;
    }
  }
}

async function handleClick(type, value) {
  switch (type) {
    case 'tab':
      tab = value;
      editId = null;
      render();
      app.querySelector(`[data-action="tab"][data-value="${value}"]`)?.focus({ preventScroll: true });
      break;
    case 'copy': await copy(value); break;
    case 'forget': forget(value); render(); break;
    case 'edit-player':
      editId = value ? Number(value) : null;
      render();
      if (editId) {
        app.querySelector('.edit-panel')?.scrollIntoView({ block: 'center' });
        app.querySelector('.edit-panel input')?.focus({ preventScroll: true });
      }
      break;
    case 'remove-rule':
      if (route.name === 'quick') {
        quick.rules.splice(Number(value), 1);
        render();
      } else {
        shownPairs = proposed = null;
        fresh(await action('exclusions', { rules: data.rules.filter((_, i) => i !== Number(value)) }), 'Исключение удалено');
      }
      break;
    case 'draw':
    case 'publish-preview': {
      const pins = type === 'publish-preview' ? proposed : {};
      if (!await confirmAction('Провести жеребьёвку?', 'Участники смогут открыть результаты по своим ссылкам.', 'Опубликовать')) return;
      const updated = await action('draw', { pins });
      shownPairs = proposed = null;
      fresh(updated, 'Результаты опубликованы');
      break;
    }
    case 'show-pairs':
      if (!shownPairs && !await confirmAction('Открыть все пары?', 'Вы увидите, кто кому готовит подарок.', 'Открыть пары')) return;
      shownPairs = shownPairs ? null : (await action('pairs')).pairs;
      render();
      break;
    case 'late': {
      const updated = await action('add_late');
      shownPairs = proposed = null;
      fresh(updated, 'Новые участники распределены');
      break;
    }
    case 'reset':
      if (!await confirmAction('Сбросить жеребьёвку?', 'Результаты, статусы подарков и переписка в парах будут удалены.', 'Сбросить')) return;
      shownPairs = proposed = null;
      fresh(await action('reset'), 'Жеребьёвка сброшена');
      break;
    case 'remove-player':
    case 'remove-self':
      if (!await confirmAction('Удалить карточку?', 'Карточка и её личная ссылка перестанут действовать.', 'Удалить карточку')) return;
      if (type === 'remove-self') {
        await action('remove');
        forget(url('play', route.token));
        location.assign('/games');
      } else {
        const updated = await action('remove', { id: Number(value) });
        shownPairs = proposed = editId = null;
        fresh(updated, 'Карточка удалена');
      }
      break;
    case 'reveal': fresh(await action('reveal')); break;
    case 'refresh': fresh(await request('game')); break;
    case 'cohost': fresh(await action('add_co_host'), 'Ссылка соорганизатора добавлена'); break;
    case 'remove-cohost': fresh(await action('remove_co_host', { token: value }), 'Доступ отозван'); break;
    case 'mail': await action('mail', { id: Number(value) }); notify('Письмо отправлено'); break;
  }
}

app.addEventListener('submit', async event => {
  const form = event.target.closest('form[data-submit]');
  if (!form) return;
  event.preventDefault();
  const indicator = form.querySelector('button[type="submit"]');
  const error = form.querySelector('.error');
  indicator.disabled = true;
  error.hidden = true;
  try { await handleSubmit(form, new FormData(form)); }
  catch (problem) {
    if (problem.name !== 'AbortError') { error.textContent = errorText(problem); error.hidden = false; }
  }
  finally { indicator.disabled = false; }
});

app.addEventListener('click', async event => {
  const target = event.target.closest('button[data-action]');
  if (!target || target.disabled) return;
  target.disabled = true;
  try { await handleClick(target.dataset.action, target.dataset.value); }
  catch (problem) { if (problem.name !== 'AbortError') notify(errorText(problem)); }
  finally { target.disabled = false; }
});

app.addEventListener('change', event => {
  if (event.target.name?.startsWith('pin-')) {
    const publish = app.querySelector('[data-action="publish-preview"]');
    if (publish) publish.disabled = true;
  }
  if (event.target.id !== 'chat-channel') return;
  activeChat = event.target.value;
  app.querySelector('#chat-log').textContent = 'Загружаем сообщения…';
  loadChat();
});

document.querySelector('.skip-link').addEventListener('click', event => {
  event.preventDefault();
  const target = home.hidden ? app : document.querySelector('#content');
  target.focus();
  target.scrollIntoView();
});
window.addEventListener('hashchange', () => navigate());
setInterval(loadChat, 4500);
startHero(document.querySelector('.hero'));
motion();
mountAll();
navigate(true);
