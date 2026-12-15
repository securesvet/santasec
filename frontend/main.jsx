import { createSignal } from 'solid-js';
import { render as mountSolid } from 'solid-js/web';
import { AccountControls, RecipientCard, Screen } from './views.jsx';
import { uploadPortrait } from './avatar-crop.jsx';
import { previewTreeInFrame } from './tree-home-preview.jsx';
import { gamePath, invitePath, legacyPath as url, validGameSlug } from './game-links.js';
import { startHero } from '../public/hero.js';
import { portrait, playReveal, playPack, stormTransition } from '../public/letter.js';
import { connectChat } from './chat-live.js';
import { readDrawDate } from './draw-schedule.js';

const home = document.querySelector('#home');
const app = document.querySelector('#app');
const toast = document.querySelector('#toast');
const initialGallery = document.querySelector('#tree-gallery-data');
const galleryPage = initialGallery ? JSON.parse(initialGallery.textContent) : null;
const galleryTitle = document.title;
const [screen, setScreen] = createSignal(galleryPage
  ? { name: 'trees', galleryPage, signIn: requireLogin }
  : { name: 'loading' });
const [chatView, setChatView] = createSignal({});
const [activity, setActivity] = createSignal({});
const [chatOffline, setChatOffline] = createSignal(false);
const headerFields = ['email', 'name', 'avatar', 'tree_moderator'];
const [headerAccount, setHeaderAccount] = createSignal(undefined, {
  equals: (previous, next) => (previous === undefined) === (next === undefined) &&
    headerFields.every(field => previous?.[field] === next?.[field]),
});
const [alerts, setAlerts] = createSignal({ items: [], unread: 0 });
const controls = document.querySelector('.topbar-account');
controls.replaceChildren();
mountSolid(() => <AccountControls account={headerAccount()} alerts={alerts()} />, controls);
if (galleryPage) app.replaceChildren();
mountSolid(() => <Screen state={screen()} messages={chatView()} activity={activity()} offline={chatOffline()} />, app);
const gamesKey = 'santasec-games';
const pendingLoginKey = 'santasec-pending-login';
const loginDestinationKey = 'santasec-login-destination';
const otpLength = 6;
const submittedOtp = new WeakMap();
let route = {};
let data;
let account;
let accountGames = [];
let loginChallenge;
let loginEmail = '';
let loginRetry;
let loginTimer;
let sendingLoginCode = false;
let tab = 'draw';
let editId = null;
let shownPairs = null;
let proposed = null;
let activeChat = '';
let generation = 0;
let requestedUrl = '';
let toastTimer;
let chatLoading;
let chatRetry;
let closeStream;
let nextTyping = 0;
const typingTimers = new Map();
let chatRevision = 0;
let rosterLoading = false;
let nextInviteRefresh = 0;
let drawTransition = false;
let alertsEmail;
let alertsRequest;
let chatViewKey = '';
const treePages = ['trees', 'trees/upload', 'trees/mine', 'trees/moderation', 'trees/home'];

const e = (value = '') => String(value ?? '').replace(/[&<>"']/g, char => ({
  '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
})[char]);
const playPath = (panel = '') => gamePath(route.slug, 'play', panel);
const fullUrl = hash => new URL(hash, location.href).href;
const errorText = error => error.message || 'Не удалось выполнить действие.';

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
  if (!response.ok) {
    const error = new Error(result.error || 'Сервер не смог обработать запрос. Проверьте поля и попробуйте ещё раз.');
    error.status = response.status;
    if (response.status === 429) error.retryAfter = Number(response.headers.get('Retry-After'));
    throw error;
  }
  return result;
}

const action = (op, payload = {}) => request('action', { op, ...payload });
const accountRequest = (operation = '', payload) => request('account' + operation, payload, null);

function getSaved() {
  try {
    const saved = JSON.parse(localStorage.getItem(gamesKey) || '[]');
    return Array.isArray(saved) ? saved : [];
  } catch { return []; }
}

function forget(href) {
  try { localStorage.setItem(gamesKey, JSON.stringify(getSaved().filter(item => item.href !== href))); }
  catch { /* A browser may disable local storage. */ }
}

function onHome(hash, initial) {
  home.hidden = false;
  app.hidden = true;
  document.body.classList.remove('in-app');
  document.title = 'Тайный Санта — бесплатная жеребьёвка онлайн';
  loadSantaCount();
  requestAnimationFrame(() => {
    const anchor = ['#how', '#faq', '#content'].includes(hash) && document.getElementById(hash.slice(1));
    if (anchor) {
      anchor.scrollIntoView();
      if (hash === '#content') anchor.focus({ preventScroll: true });
    } else if (!initial) window.scrollTo(0, 0);
  });
}

async function loadSantaCount() {
  const counter = document.querySelector('[data-santa-counter]');
  try {
    const stats = await request('stats', null, null);
    if (!Number.isSafeInteger(stats.registered_santas) || stats.registered_santas < 0) return;
    counter.querySelector('[data-santa-count]').textContent = stats.registered_santas.toLocaleString('ru-RU');
    counter.hidden = false;
  } catch { /* The statistic is optional when the API is unavailable. */ }
}

function requireLogin(destination = location.pathname + location.search + location.hash) {
  try {
    sessionStorage.setItem(loginDestinationKey, destination);
  } catch { /* The games page is the fallback after login. */ }
  location.replace('/login');
}

function loginDestination() {
  try {
    const saved = sessionStorage.getItem(loginDestinationKey);
    sessionStorage.removeItem(loginDestinationKey);
    if (saved && /^\/(?![\\/])/.test(saved) && !saved.startsWith('/login')) return saved;
  } catch { /* Tab storage can be disabled. */ }
  return '/games';
}

function replacePath(path) {
  history.replaceState(null, '', path);
  requestedUrl = location.href;
}

function configureGamePanel() {
  const { name, panel, detail } = route;
  if (name === 'manage' && !data.drawn) shownPairs = null;
  if (panel !== 'chat') return;
  if (location.hash.startsWith('#chat')) {
    replacePath(gamePath(route.slug, name, detail ? 'chat/' + encodeURIComponent(detail) : 'chat'));
  }
  if (name === 'manage' && !data.quick) tab = 'chat';
}

async function navigate(initial = false) {
  if (requestedUrl === location.href && !initial) return;
  document.querySelector('.avatar-crop[open], .tree-viewer[open]')?.close();
  requestedUrl = location.href;
  clearTimeout(chatRetry);
  closeStream?.();
  closeStream = undefined;
  for (const timer of typingTimers.values()) clearTimeout(timer);
  typingTimers.clear();
  setActivity({});
  setChatOffline(false);
  const current = ++generation;
  const legacy = location.hash.startsWith('#/');
  const canonical = /^\/game\/([a-z0-9-]+)(?:\/(manage|play)(?:\/(chat)(?:\/([a-z0-9-]+))?)?)?\/?$/.exec(location.pathname);
  let [name, token, panel, channel] = legacy ? location.hash.slice(2).split('/')
    : canonical?.[3] ? [canonical[2], null, canonical[3], canonical[4]]
    : canonical ? [canonical[2] || 'game', null, ...location.hash.slice(1).split('/')] : [location.pathname.slice(1)];
  const sameGame = Boolean(data && account?.email && !legacy && canonical?.[2] && canonical[1] === route.slug);
  const sameRole = sameGame && name === route.name;
  const sameManagement = sameRole && name === 'manage';
  const viaParticipant = sameManagement && (panel === 'participant' || route.panel === 'participant');
  route = { name, token: sameRole ? route.token : token, panel, detail: channel, slug: canonical?.[1] };
  if (!sameRole) data = null;
  if (!sameGame) setGameAppearance();
  tab = 'draw';
  editId = null;
  if (!viaParticipant) shownPairs = proposed = null;
  activeChat = '';
  app.inert = sameGame && !sameRole;
  app.classList.toggle('tree-gallery-page', name === 'trees');
  if (!name) {
    onHome(location.hash, initial);
    try {
      const session = await accountRequest();
      if (current === generation) {
        account = session;
        renderProfileMenu();
      }
    } catch {
      if (current === generation) setHeaderAccount(account ?? null);
    }
    return;
  }

  home.hidden = true;
  app.hidden = false;
  document.body.classList.add('in-app');
  window.scrollTo(0, 0);
  if (sameRole) {
    configureGamePanel();
    render();
    (app.querySelector('.player-tabs [aria-current="page"]') || app).focus({ preventScroll: true });
    return;
  }

  if (!sameGame) {
    if (!initial) app.focus({ preventScroll: true });
    accountGames = [];
    loginChallenge = name === 'login' ? pendingLogin() : null;
    loginEmail = loginChallenge?.email || '';
    loginRetry = loginChallenge && { email: loginChallenge.email, until: loginChallenge.retryAt };
    if (name !== 'trees' || !galleryPage) setScreen({ name: 'loading' });
    try {
      const session = await accountRequest();
      if (generation !== current) return;
      if (!session.email && !['login', 'privacy', 'trees', 'join'].includes(name)) return requireLogin();
      account = session;
      renderProfileMenu();
      if (name === 'games') accountGames = await accountRequest('/games');
      if (name === 'settings') session.notificationPreferences = await accountRequest('/notifications/settings');
      if (generation !== current) return;
    } catch (error) {
      if (generation === current) {
        setHeaderAccount(account ?? null);
        if (name === 'trees' && galleryPage) render();
        else showStatus({title:'Не удалось загрузить аккаунт', lead:errorText(error),
          action:'Повторить', href:location.pathname + location.hash});
      }
      return;
    }
  }

  if (['game', 'manage', 'play', 'join', 'results'].includes(name)) {
    try {
      if (canonical && !legacy) {
        const resolved = await request(`game/resolve/${canonical[1]}/${canonical[2] || 'default'}`, null, null);
        name = route.name = resolved.role;
        token = route.token = resolved.token;
      }
      const preview = name === 'join' && (!account?.email || panel !== 'apply');
      const loaded = await request(preview ? 'game/invitation' : 'game', null, token);
      if (generation !== current) return;
      if (loaded.invitation) {
        app.inert = false;
        route.name = 'invitation';
        fresh(loaded);
        document.title = 'Приглашение · Тайный Санта';
        return;
      }
      const expected = { manage: 'owner', join: 'count', play: 'card', results: 'title' }[name];
      if (!(expected in loaded)) throw new Error('Проверьте ссылку или попросите новую у организатора.');
      const slug = validGameSlug(loaded.slug) ? loaded.slug : route.slug;
      if (name !== 'results' && !validGameSlug(slug)) throw new Error('Не удалось определить адрес игры.');
      data = loaded;
      route.slug = slug;
      if (name === 'join' && loaded.already_joined) return location.replace(gamePath(route.slug, 'play'));
      configureGamePanel();
      if (['manage', 'play'].includes(name) && (legacy || !canonical?.[2])) {
        const subsection = [panel, channel].filter(Boolean).join('/');
        replacePath(gamePath(route.slug, name, subsection));
        if (legacy) forget(url(name, token));
      }
    } catch (error) {
      if (generation === current) {
        app.inert = false;
        if (error.status === 401) return requireLogin();
        showStatus({title:'Игра недоступна', lead:errorText(error), action:'Открыть мои игры', href:'/games'});
      }
      return;
    }
  }
  app.inert = false;
  render();
  if (sameGame) app.focus({ preventScroll: true });
}

function setGameAppearance() {
  const gameScreen = ['manage', 'play', 'join', 'invitation'].includes(route.name);
  const game = Boolean(data && gameScreen);
  const drawn = data?.draw_published ?? data?.drawn;
  const loadingGame = !data && (gameScreen || route.name === 'game');
  let mutedHeader = game ? !drawn : loadingGame;
  if ((game || loadingGame) && route.slug) {
    try {
      const key = 'santasec-header:' + route.slug;
      const saved = sessionStorage.getItem(key);
      const appearance = mutedHeader ? 'muted' : 'festive';
      if (game && saved !== appearance) sessionStorage.setItem(key, appearance);
      if (loadingGame) mutedHeader = saved !== 'festive';
    } catch { /* The current game data still controls the header. */ }
  }
  document.documentElement.toggleAttribute('data-muted-header', mutedHeader);
  document.body.classList.toggle('game-muted', game && !drawn);
  document.body.classList.toggle('game-festive', game && drawn);
}

function showStatus(status) {
  setScreen({ name: 'status', status });
  document.title = status.title + ' · Тайный Санта';
}

function render() {
  setGameAppearance();
  if (route.name === 'join' || route.name === 'invitation') nextInviteRefresh = Date.now() + 60_000;
  renderProfileMenu();
  const enabled = !data?.quick && route.panel === 'chat' && ['manage', 'play'].includes(route.name)
    && !(route.name === 'play' && route.detail === 'recipient' && data?.drawn && !data.recipient);
  const contacts = enabled && data ? chatContacts() : [];
  const detail = route.detail || 'group';
  const requested = route.name === 'manage' && detail !== 'group' ? 'host:' + detail : detail;
  activeChat = contacts.find(item => item.key === requested)?.key || '';
  const key = contacts.length ? generation + ':' + activeChat : '';
  if (key !== chatViewKey) {
    chatViewKey = key;
    nextTyping = 0;
    setChatView({});
    app.querySelector('form[data-submit="chat"]')?.reset();
    const log = document.getElementById('chat-log');
    if (log) {
      delete log.dataset.snapshot;
      delete log.dataset.pendingRead;
    }
  }
  const local = route.name === 'games' ? getSaved().filter(item => item && /^\/?#\/(manage|play)\/[a-f0-9-]+$/i.test(item.href))
    .map(item => ({ ...item, href: item.href.startsWith('/') ? item.href : '/' + item.href })) : [];
  if (['create', 'games', 'manage', 'play', 'join', 'invitation', 'results', 'login', 'profile', 'settings', 'privacy', ...treePages].includes(route.name)) {
    setScreen({ name: enabled ? 'chat' : route.name, route, data, account, tab, editId, shownPairs, proposed, contacts,
      loginChallenge, loginEmail, activeChat, games: [...accountGames, ...local], galleryPage, signIn: requireLogin });
  } else {
    showStatus({ title: 'Страница не найдена' });
  }
  const title = app.querySelector('h1')?.textContent;
  document.title = route.name === 'trees' && galleryPage ? galleryTitle : title ? title + ' · Тайный Санта' : 'Тайный Санта';
  if (enabled) {
    closeStream ??= connectChat(route.slug, route.name, loadChat, receiveChatEvent, setChatOffline);
    loadChat();
  }
  updateLoginCooldown();
}

function renderProfileMenu() {
  if (account !== undefined) setHeaderAccount(account);
  if (alertsEmail !== account?.email) {
    alertsEmail = account?.email;
    notificationMenu.open = false;
    renderNotifications([], 0);
    if (alertsEmail) loadNotifications();
  }
}

function renderNotifications(items, unread) {
  setAlerts({ items, unread });
}

async function loadNotifications() {
  if (!account?.email || document.hidden || alertsRequest === generation) return;
  const active = generation;
  alertsRequest = active;
  try {
    const { items, unread } = await accountRequest('/notifications');
    if (Array.isArray(items) && Number.isSafeInteger(unread)) renderNotifications(items, unread);
  } catch { /* Leave the last successful list visible. */ }
  finally { if (alertsRequest === active) alertsRequest = undefined; }
}

function readSettings(fields) {
  const mode = fields.get('draw-mode');
  return {
    title: fields.get('title'), avatar: fields.get('avatar') || '', budget: fields.get('budget'), date: fields.get('date'),
    rules: fields.get('rules'), address: fields.has('address'), circle: mode === 'circle', reciprocal: mode === 'reciprocal',
    questions: fields.get('questions').split('\n').map(s => s.trim()).filter(Boolean),
  };
}

function updateOtp(input, autoSubmit = false) {
  const code = input.value.replace(/[^0-9]/g, '').slice(0, otpLength);
  if (code !== input.value) input.value = code;
  const current = Math.min(input.selectionStart ?? code.length, otpLength - 1);
  input.nextElementSibling.querySelectorAll('.otp-slot').forEach((slot, index) => {
    slot.textContent = code[index] || '';
    slot.classList.toggle('current', index === current);
  });
  if (autoSubmit && code.length === otpLength && code !== submittedOtp.get(input)
      && !input.form.querySelector('button[type="submit"]').disabled) {
    input.form.requestSubmit();
  }
}

function readCard(fields, settings) {
  return { name: fields.get('name'), avatar: fields.get('avatar') || '', wishes: fields.get('wishes') || '', address: fields.get('address') || '',
    email: fields.get('email') || '', answers: (settings.questions || []).map((_, i) => fields.get('q' + i) || '') };
}

function letterFace(card, hat = false) {
  return `${portrait(card.avatar, card.name, hat)}<strong>${e(card.name)}</strong>
    ${card.wishes ? `<span class="note-wish">${e(card.wishes)}</span>` : ''}`;
}

async function packCard(card, destination) {
  const current = generation;
  setScreen({ name: 'packing', face: letterFace(card, data.draw_published) });
  app.focus({ preventScroll: true });
  window.scrollTo(0, 0);
  await playPack(app.querySelector('[data-letter-phase]'));
  if (current !== generation) return;
  const next = new URL(destination, location.href);
  if (next.pathname === location.pathname && next.search === location.search) {
    if (next.href !== location.href) {
      history.pushState(null, '', next);
      navigate();
    } else {
      render();
    }
  } else {
    location.assign(next);
  }
}

function chatContacts(role = route.name) {
  const group = {
    key: 'group', name: 'Общий чат', avatar: data.settings.avatar || 'snowman',
    detail: 'Сообщения видят все участники и организаторы игры',
  };
  if (role === 'manage') return [group, ...data.players.map(p => ({
    key: 'host:' + p.id, name: p.card.name, avatar: p.card.avatar,
  }))];
  const contacts = [group];
  if (data.recipient) contacts.push({
    key: 'recipient', name: data.recipient.name, avatar: data.recipient.avatar, detail: 'Ваш подопечный',
  });
  if (data.drawn) contacts.push({ key: 'santa', name: 'Мой Тайный Санта' });
  if (data.host_chat) contacts.push({
    key: 'host', name: 'Организаторы игры',
  });
  return contacts;
}

function chatParams() {
  const [channel, id] = activeChat.split(':');
  return { channel, target: id ? Number(id) : null };
}

function showChat(messages) {
  const log = document.getElementById('chat-log');
  if (!log) return;
  const snapshot = JSON.stringify(messages);
  if (log.dataset.snapshot === snapshot && !chatView().error) return;
  const atBottom = !log.dataset.snapshot || log.scrollHeight - log.clientHeight - log.scrollTop < 70;
  log.dataset.snapshot = snapshot;
  setChatView({ items: messages });
  if (atBottom) log.scrollTop = log.scrollHeight;
}

function dialogActivity(dialog, state) {
  setActivity(previous => ({ ...previous, [dialog]: state }));
}

function receiveChatEvent({ kind, dialog, mine }) {
  if (kind === 'typing') {
    clearTimeout(typingTimers.get(dialog));
    typingTimers.set(dialog, setTimeout(() => {
      typingTimers.delete(dialog);
      dialogActivity(dialog, { ...activity()[dialog], typing: false });
    }, 3500));
    dialogActivity(dialog, { ...activity()[dialog], typing: true });
    return;
  }
  if (kind === 'message' && !mine) {
    clearTimeout(typingTimers.get(dialog));
    typingTimers.delete(dialog);
    dialogActivity(dialog, { unread: activeChat !== dialog });
  }
  if (activeChat === dialog && !(kind === 'receipt' && mine)) loadChat();
}

async function loadChat() {
  clearTimeout(chatRetry);
  const log = document.getElementById('chat-log');
  if (!log || !activeChat || document.hidden) return;
  const key = chatViewKey;
  // A notification can race both the first fetch and sending a message.
  if (chatLoading?.key === key) {
    chatLoading.again = true;
    return;
  }
  const task = chatLoading = { key };
  const revision = chatRevision;
  try {
    const viewingLatest = !log.dataset.snapshot || log.scrollHeight - log.clientHeight - log.scrollTop < 70;
    const messages = await action('chat', { ...chatParams(), mark_read: viewingLatest });
    if (log.isConnected && task === chatLoading && key === chatViewKey) {
      if (revision !== chatRevision) task.again = true;
      else {
        showChat(messages);
        if (viewingLatest) delete log.dataset.pendingRead;
        else if (log.scrollHeight - log.clientHeight - log.scrollTop < 70) task.again = true;
        else log.dataset.pendingRead = 'true';
      }
    }
  } catch (error) {
    if (log.isConnected && task === chatLoading && key === chatViewKey && error.name !== 'AbortError') {
      if ([401, 403, 404].includes(error.status)) {
        closeStream?.();
        closeStream = undefined;
        setChatView({error: errorText(error)});
      } else {
        if (!log.dataset.snapshot) setChatView({error:errorText(error)});
        // A transcript request can fail even while the event stream is open.
        if (!error.status || error.status >= 500) chatRetry = setTimeout(loadChat, 3000);
      }
    }
  } finally {
    if (task === chatLoading) {
      chatLoading = undefined;
      if (task.again && key === chatViewKey) loadChat();
    }
  }
}

function confirmAction(title, text, label) {
  return new Promise(resolve => {
    const dialog = document.createElement('dialog');
    dialog.className = 'dialog';
    const dispose = mountSolid(() => <form method="dialog" class="stack">
      <h2>{title}</h2><p>{text}</p>
      <div class="actions"><button value="cancel" class="btn btn-secondary" autofocus>Отмена</button>
        <button value="confirm" class="btn btn-primary">{label}</button></div>
    </form>, dialog);
    document.body.append(dialog);
    dialog.addEventListener('close', () => { const accepted = dialog.returnValue === 'confirm'; dispose(); dialog.remove(); resolve(accepted); });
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
  render();
  if (message) notify(message);
}

function pendingLogin() {
  try {
    const pending = JSON.parse(sessionStorage.getItem(pendingLoginKey));
    if (pending?.expiresAt > Date.now() && typeof pending.challenge === 'string' && typeof pending.email === 'string') {
      return pending;
    }
  } catch { /* Login remains available when tab storage is disabled. */ }
  storePendingLogin(null);
  return null;
}

function storePendingLogin(pending) {
  try {
    if (pending) sessionStorage.setItem(pendingLoginKey, JSON.stringify(pending));
    else sessionStorage.removeItem(pendingLoginKey);
  } catch { /* Reloading a tab may require another code. */ }
}

function updateLoginCooldown() {
  clearTimeout(loginTimer);
  if (route.name !== 'login') return;
  const emailField = app.querySelector('form[data-submit="request-code"] input[name=email]');
  const send = app.querySelector('form[data-submit="request-code"] button[type=submit], [data-action="resend-code"]');
  if (!send) return;
  const email = (emailField?.value ?? loginChallenge?.email ?? '').trim().toLowerCase();
  const remaining = loginRetry?.email.toLowerCase() === email
    ? Math.max(0, Math.ceil((loginRetry.until - Date.now()) / 1000)) : 0;
  const verifying = Boolean(app.querySelector('form[data-submit="verify-code"][aria-busy="true"]'));
  send.disabled = sendingLoginCode || verifying || remaining > 0;
  const label = emailField ? 'Получить код' : 'Отправить код снова';
  send.textContent = sendingLoginCode ? 'Отправляем…' : remaining ? `Повторить через ${remaining} с` : label;
  const reset = app.querySelector('[data-action="reset-login"]');
  if (reset) reset.disabled = sendingLoginCode || verifying;
  if (remaining > 0) loginTimer = setTimeout(updateLoginCooldown, 1000);
}

async function sendLoginCode(email) {
  sendingLoginCode = true;
  updateLoginCooldown();
  try {
    const { challenge, retry_after = 60, expires_in = 600 } = await accountRequest('/code', { email });
    const now = Date.now();
    const retryAt = now + retry_after * 1000;
    loginChallenge = { email, challenge, retryAt, expiresAt: now + expires_in * 1000 };
    loginRetry = { email, until: retryAt };
    storePendingLogin(loginChallenge);
    render();
    app.querySelector('input[name="code"]')?.focus();
  } catch (error) {
    if (error.retryAfter > 0) loginRetry = { email, until: Date.now() + error.retryAfter * 1000 };
    throw error;
  } finally {
    sendingLoginCode = false;
    updateLoginCooldown();
  }
}

async function handleSubmit(form, fields) {
  const type = form.dataset.submit;
  const settings = data?.settings;
  switch (type) {
    case 'add-host':
      fresh(await action('add_co_host', { email: fields.get('email') }), 'Ссылка соорганизатора создана');
      form.reset();
      break;
    case 'request-code':
      await sendLoginCode(fields.get('email').trim());
      break;
    case 'verify-code':
      await accountRequest('/verify', { challenge: loginChallenge.challenge, code: fields.get('code').trim() });
      storePendingLogin(null);
      location.replace(loginDestination());
      break;
    case 'profile': {
      const profile = await accountRequest('/profile', { name: fields.get('name'), avatar: fields.get('avatar') || '' });
      account = { ...account, ...profile };
      render();
      notify('Профиль сохранён');
      break;
    }
    case 'notification-settings': {
      const { enabled, messages, draws, tree_reviews: treeReviews } = form.elements;
      account.notificationPreferences = await accountRequest('/notifications/settings', {
        enabled: enabled.checked, messages: messages.checked, previews: form.elements.previews.checked, draws: draws.checked, tree_reviews: treeReviews.checked,
      });
      notify('Настройки уведомлений сохранены');
      break;
    }
    case 'create': {
      const game = await request('games', { settings: readSettings(fields), draw_at: readDrawDate(fields.get('draw-at')) });
      location.assign(validGameSlug(game.slug) ? gamePath(game.slug, 'play') : url('manage', game.token));
      break;
    }
    case 'join': {
      const card = readCard(fields, settings);
      const joined = await action('join', { card });
      const destination = validGameSlug(joined.slug) ? gamePath(joined.slug, 'play') : url('play', joined.token);
      await packCard(card, destination);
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
    case 'card': {
      const updated = await action('edit_card', { card: readCard(fields, settings) });
      if (updated.card_changed) {
        data = updated;
        await packCard(updated.card, playPath());
      } else {
        fresh(updated);
        app.querySelector('#my-card button[type=submit]')?.focus({ preventScroll: true });
      }
      break;
    }
    case 'edit-player':
      fresh(await action('edit_card', { card: readCard(fields, settings), id: editId }), 'Анкета сохранена');
      break;
    case 'settings':
      shownPairs = proposed = null;
      fresh(await action('settings', { settings: readSettings(fields) }), 'Настройки сохранены');
      break;
    case 'schedule-draw': {
      const at = readDrawDate(fields.get('draw-at'), data.draw_schedule?.at);
      fresh(await action('schedule_draw', { at }), 'Расписание сохранено');
      break;
    }
    case 'preview': {
      const pins = Object.fromEntries([...fields].filter(([key, value]) => key.startsWith('pin-') && value)
        .map(([key, value]) => [key.slice(4), Number(value)]));
      proposed = (await action('draw_preview', { pins })).pairs;
      render();
      break;
    }
    case 'chat': {
      const channel = activeChat;
      const payload = { ...chatParams(), text: fields.get('message') };
      const photo = fields.get('photo');
      const result = photo ? await request('chat/images', { ...payload, photo }) : await action('chat', payload);
      if (channel === activeChat && form.isConnected) {
        chatRevision += 1;
        nextTyping = 0;
        form.reset();
        showChat(result);
      }
      break;
    }
  }
}

async function handleClick(type, value) {
  switch (type) {
    case 'join-start': {
      const destination = invitePath(route.slug, 'join', route.token) + '/apply';
      if (!account?.email) requireLogin(destination);
      else location.assign(destination);
      break;
    }
    case 'chat-select':
      dialogActivity(value, { ...activity()[value], unread: false });
      route.panel = 'chat';
      route.detail = value.replace(/^host:/, '');
      replacePath(gamePath(route.slug, route.name, 'chat/' + route.detail));
      render();
      app.querySelector('.chat-contacts button[aria-pressed=true]')?.focus({ preventScroll: true });
      break;
    case 'tab':
      tab = value;
      editId = null;
      render();
      app.querySelector(`[data-action="tab"][data-value="${value}"]`)?.focus({ preventScroll: true });
      break;
    case 'copy': await copy(value); break;
    case 'resend-code':
      await sendLoginCode(loginChallenge.email);
      notify('Новый код отправлен');
      break;
    case 'reset-login':
      loginEmail = loginChallenge.email;
      loginChallenge = null;
      storePendingLogin(null);
      render();
      app.querySelector('input[name="email"]')?.select();
      break;
    case 'accept-invitation': {
      const accepted = await action('accept_invitation');
      location.replace(gamePath(accepted.slug, accepted.role));
      break;
    }
    case 'renew-invitation':
    case 'revoke-invitation': {
      const revoke = type === 'revoke-invitation';
      if (!await confirmAction(revoke ? 'Отозвать приглашение?' : 'Создать новое приглашение?',
        'Старая ссылка перестанет действовать.', revoke ? 'Отозвать' : 'Создать')) return;
      fresh(await action('refresh_invitation', { id: Number(value), revoke }), revoke ? 'Приглашение отозвано' : 'Ссылка обновлена');
      break;
    }
    case 'logout-all':
      if (!await confirmAction('Выйти на всех устройствах?', 'Для входа потребуется новый код из письма.', 'Выйти')) return;
      await accountRequest('/logout-all', {});
      location.replace('/');
      break;
    case 'account-logout':
      await accountRequest('/logout', {});
      location.assign('/');
      break;
    case 'edit-player':
      editId = value ? Number(value) : null;
      render();
      if (editId) {
        app.querySelector('.edit-panel')?.scrollIntoView({ block: 'center' });
        app.querySelector('.edit-panel input')?.focus({ preventScroll: true });
      }
      break;
    case 'draw':
    case 'publish-preview': {
      const pins = type === 'publish-preview' ? proposed : {};
      if (!await confirmAction('Провести жеребьёвку?', 'Участники смогут открыть результаты по своим ссылкам.', 'Опубликовать')) return;
      const updated = await action('draw', { pins });
      shownPairs = proposed = null;
      await showPublishedDraw(updated);
      break;
    }
    case 'cancel-draw-schedule':
      fresh(await action('schedule_draw', { at: null }), 'Расписание отменено');
      break;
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
    case 'remove-self': {
      const own = type === 'remove-player' && Number(value) === data.own_player_id;
      const confirmed = own
        ? await confirmAction('Выйти из участников?', 'Вы сохраните доступ к управлению игрой.', 'Удалить себя')
        : await confirmAction('Удалить карточку?', 'Карточка и её личная ссылка перестанут действовать.', 'Удалить карточку');
      if (!confirmed) return;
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
    }
    case 'reveal': {
      const current = generation;
      const followDialog = route.panel === 'chat' && route.detail === 'recipient';
      const scene = app.querySelector('[data-reveal-slot]');
      const updated = await action('reveal');
      if (current !== generation) return;
      const preview = document.createElement('div');
      preview.inert = true;
      const dispose = mountSolid(() => <RecipientCard recipient={updated.recipient} settings={updated.settings}
        chatHref={updated.quick ? null : playPath('chat/recipient')} />, preview);
      try {
        await playReveal(scene, preview);
      } finally {
        dispose();
        if (generation === current) {
          fresh(updated);
          if (!followDialog) app.querySelector('.recipient-name h2')?.focus({ preventScroll: true });
        }
      }
      break;
    }
    case 'remove-cohost': fresh(await action('remove_co_host', { token: value }), 'Доступ отозван'); break;
    case 'mail': await action('mail', { id: Number(value) }); notify('Письмо отправлено'); break;
  }
}

app.addEventListener('submit', async event => {
  const form = event.target.closest('form[data-submit]');
  if (!form) return;
  event.preventDefault();
  const indicator = form.querySelector('button[type="submit"]');
  const error = form.querySelector('[data-form-error]') || form.querySelector('.error');
  if (indicator.disabled) return;
  const otp = form.querySelector('[data-otp]');
  indicator.disabled = true;
  error.hidden = true;
  if (otp) {
    submittedOtp.set(otp, otp.value);
    otp.readOnly = true;
    form.setAttribute('aria-busy', 'true');
    indicator.textContent = 'Проверяем…';
    updateLoginCooldown();
  }
  try { await handleSubmit(form, new FormData(form)); }
  catch (problem) {
    if (problem.name !== 'AbortError') { error.textContent = errorText(problem); error.hidden = false; }
    if (otp && problem.status === 401) {
      otp.value = '';
      otp.readOnly = false;
      submittedOtp.delete(otp);
      updateOtp(otp);
      otp.focus();
    }
  }
  finally {
    indicator.disabled = false;
    if (otp) {
      otp.readOnly = false;
      form.removeAttribute('aria-busy');
      indicator.textContent = 'Войти';
    }
    if (otp || form.dataset.submit === 'request-code') updateLoginCooldown();
  }
});

async function dispatchAction(event) {
  const target = event.target.closest('button[data-action]');
  if (!target || target.disabled) return;
  target.disabled = true;
  try { await handleClick(target.dataset.action, target.dataset.value); }
  catch (problem) { if (problem.name !== 'AbortError') notify(errorText(problem)); }
  finally {
    target.disabled = false;
    if (target.dataset.action === 'resend-code') updateLoginCooldown();
  }
}

app.addEventListener('click', event => {
  const switchRole = event.target.closest('.game-role-switch a');
  if (switchRole && event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    history.pushState(null, '', switchRole.href);
    navigate();
    return;
  }
  dispatchAction(event);
});

app.addEventListener('input', event => {
  if (event.target.matches('.chat-compose textarea') && activeChat && event.target.value.trim() && Date.now() >= nextTyping) {
    nextTyping = Date.now() + 1800;
    action('typing', chatParams()).catch(() => {});
  }
  if (!event.isComposing && event.target.matches('[data-otp]')) updateOtp(event.target, true);
  if (event.target.matches('form[data-submit="request-code"] input[name=email]')) updateLoginCooldown();
});

app.addEventListener('paste', event => {
  if (!event.target.matches('[data-otp]') || event.target.readOnly) return;
  const code = event.clipboardData?.getData('text').replace(/[\s-]/g, '');
  if (!code || code.length !== otpLength || /[^0-9]/.test(code)) return;
  event.preventDefault();
  event.target.value = code;
  updateOtp(event.target, true);
});

app.addEventListener('change', event => {
  if (event.target.matches('[data-otp]')) updateOtp(event.target, true);
  if (event.target.matches('form[data-submit="notification-settings"] [name="enabled"]')) {
    event.target.form.querySelector('.notification-types').disabled = !event.target.checked;
  }
  if (event.target.matches('[data-avatar-file]')) {
    uploadPortrait(event.target);
    return;
  }
  if (event.target.name?.startsWith('pin-')) {
    const publish = app.querySelector('[data-action="publish-preview"]');
    if (publish) publish.disabled = true;
  }
});

const profileMenu = document.querySelector('.profile-menu');
const notificationMenu = document.querySelector('.notification-menu');
profileMenu.addEventListener('click', dispatchAction);
notificationMenu.addEventListener('toggle', () => { if (notificationMenu.open) loadNotifications(); });
notificationMenu.addEventListener('click', async event => {
  const notice = event.target.closest('a[data-notice]');
  const all = event.target.closest('.notification-read-all');
  if (!notice && !all) return;
  if (notice && (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey)) return;
  event.preventDefault();
  try {
    await accountRequest('/notifications/read', notice ? { id: Number(notice.dataset.notice) } : {});
    await loadNotifications();
  } catch (error) {
    if (!notice && error.name !== 'AbortError') notify(errorText(error));
  }
  if (notice) {
    notificationMenu.open = false;
    location.assign(notice.href);
  }
});
document.addEventListener('click', event => {
  for (const menu of [profileMenu, notificationMenu]) {
    if (menu.open && !menu.contains(event.target)) menu.open = false;
  }
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape') {
    const open = [profileMenu, notificationMenu].find(menu => menu.open);
    if (open) {
      open.open = false;
      open.querySelector('summary').focus();
    }
  }
  if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.target.matches('.chat-compose textarea')) {
    event.preventDefault();
    const form = event.target.form;
    if (!form.querySelector('[type=submit]').disabled) form.requestSubmit();
  }
});

document.querySelector('.home-paper a')?.addEventListener('click', async event => {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const link = event.currentTarget;
  const scene = link.parentElement;
  event.preventDefault();
  if (scene.hasAttribute('aria-busy')) return;
  const current = generation;
  const slot = document.createElement('div');
  slot.append(scene.querySelector('template').content.cloneNode(true));
  scene.setAttribute('aria-busy', 'true');
  let leftPage = false;
  const reset = () => {
    leftPage = true;
    slot.remove();
    delete scene.dataset.unfold;
    scene.removeAttribute('aria-busy');
  };
  // Returning from another link mid-animation must not redirect to /create.
  window.addEventListener('pagehide', reset, { once: true });
  try {
    await playReveal(scene, slot);
    if (slot.isConnected && !leftPage) await new Promise(resolve => setTimeout(resolve, 550));
  } finally {
    if (!leftPage && generation === current) {
      location.assign(link.href);
    } else {
      window.removeEventListener('pagehide', reset);
      reset();
    }
  }
});

document.querySelector('.skip-link').addEventListener('click', event => {
  event.preventDefault();
  const target = home.hidden ? app : document.querySelector('#content');
  target.focus();
  target.scrollIntoView();
});
async function showPublishedDraw(updated) {
  const current = generation;
  drawTransition = true;
  try {
    await stormTransition(() => {
      if (current !== generation) return;
      if (route.name === 'manage') tab = 'draw';
      fresh(updated);
      window.scrollTo(0, 0);
    });
  } finally {
    drawTransition = false;
  }
}

async function refreshRoster() {
  const onPlayerBoard = route.name === 'play' && (!route.panel || ['draw', 'letter'].includes(route.panel));
  const chatBeforeDraw = route.panel === 'chat' && !data?.drawn && ['play', 'manage'].includes(route.name);
  const onManagerBoard = route.name === 'manage' && route.panel !== 'participant' && tab === 'draw'
    && !editId && !app.querySelector('.add-player[open]');
  if (!data || data.quick || rosterLoading || drawTransition || document.hidden) return;
  const preview = route.name === 'join' && (!account?.email || route.panel !== 'apply');
  const invitation = preview || route.name === 'invitation';
  if (invitation) {
    // Recheck promptly at the deadline, otherwise avoid repeatedly downloading the game photo.
    const due = data.draw_at && Date.now() >= data.draw_at * 1000;
    if (data.drawn || (!due && Date.now() < nextInviteRefresh)) return;
    nextInviteRefresh = Date.now() + 60_000;
  } else if (!onPlayerBoard && !onManagerBoard && !chatBeforeDraw) return;
  const pendingEdit = '[data-reveal-slot][data-unfold], .letter-pack, form:focus-within, button:disabled';
  if (app.querySelector(pendingEdit)) return;
  const before = data;
  rosterLoading = true;
  try {
    const updated = await request(preview ? 'game/invitation' : 'game');
    if (invitation) {
      if (before !== data) return;
      if (preview && updated.already_joined) return location.replace(gamePath(route.slug, 'play'));
      if (!preview && !updated.invitation) return navigate(true);
      if (JSON.stringify(before) !== JSON.stringify(updated)) fresh(updated);
      return;
    }
    if (before === data && !app.querySelector('.add-player[open], ' + pendingEdit) &&
      JSON.stringify(before) !== JSON.stringify(updated)) {
      if (!chatBeforeDraw && !(before.draw_published ?? before.drawn) && (updated.draw_published ?? updated.drawn)) {
        await showPublishedDraw(updated);
      } else {
        fresh(updated);
      }
    }
  } catch {
    // Leave the last successful roster visible until a later refresh succeeds.
  } finally {
    rosterLoading = false;
  }
}

window.addEventListener('hashchange', () => navigate());
window.addEventListener('popstate', () => navigate());
document.addEventListener('visibilitychange', loadChat);
app.addEventListener('scroll', event => {
  const log = event.target;
  if (log.id === 'chat-log' && log.dataset.pendingRead && log.scrollHeight - log.clientHeight - log.scrollTop < 5) {
    delete log.dataset.pendingRead;
    loadChat();
  }
}, true);
setInterval(loadNotifications, 20_000);
setInterval(refreshRoster, 5500);
const hero = document.querySelector('.hero');
const showTree = hero && startHero(hero);
if (location.pathname === '/trees/preview' && showTree) {
  previewTreeInFrame(showTree);
  loadSantaCount();
} else {
  navigate(true);
}
