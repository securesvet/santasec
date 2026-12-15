import { For, Index, Match, Show, Switch, createMemo, createSignal, onCleanup, onMount } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import { portraits, photoSource, sealedLetter, packingLetter } from '../public/letter.js';
import { gamePath, invitePath } from './game-links.js';
import { makeJpeg } from './photo.js';
import { drawCountdown, drawDateInput } from './draw-schedule.js';
import { ModerateTrees, MyTrees, TreeGallery, TreeHomeEditor, TreeUpload } from './trees.jsx';

const playPath = (state, panel) => gamePath(state.route.slug, 'play', panel);
const managePath = (state, panel) => gamePath(state.route.slug, 'manage', panel);
const drawStatus = drawn => drawn ? 'Жеребьёвка проведена' : 'Жеребьёвка ещё не проведена';
const fullName = item => item.name || item.email;
const selected = (value, wanted) => String(value) === String(wanted);

function Portrait(props) {
  const avatar = () => Object.hasOwn(portraits, props.avatar) ? props.avatar : '';
  const fallback = () => portraits[avatar()][0] || Array.from((props.name || '').trim().toLocaleUpperCase('ru'))[0] || '•';
  return <span class="portrait" data-portrait={avatar() || 'initial'} aria-hidden="true">
    <Show when={photoSource(props.avatar)} fallback={<span class="portrait-face">{fallback()}</span>}>
      {photo => <img class="portrait-photo" src={photo()} alt="" width="256" height="256" />}
    </Show>
    <Show when={props.hat}><img class="portrait-hat" src="/assets/santa-hat.png" width="64" height="64" alt="" /></Show>
  </span>;
}

function PortraitPicker(props) {
  const photo = () => photoSource(props.avatar) ? props.avatar : '';
  return <fieldset class="portrait-picker">
    <legend>{props.label || 'Аватарка'}</legend>
    <div class="portrait-choices">
      <For each={Object.entries(portraits)}>{([key, [, label]]) => <label class="portrait-choice">
        <input type="radio" name="avatar" value={key} checked={key === (props.avatar ?? '')} />
        <Portrait avatar={key} name={props.name || 'А'} />
        <span class="visually-hidden">{label}</span>
      </label>}</For>
      <label class="portrait-choice portrait-uploaded" hidden={!photo()}>
        <input type="radio" name="avatar" value={photo()} checked={Boolean(photo())} />
        <span data-avatar-preview><Show when={photo()}><Portrait avatar={photo()} name={props.name} /></Show></span>
        <span class="visually-hidden">Загруженное фото</span>
      </label>
    </div>
    <label class="avatar-file btn btn-quiet">Загрузить фото
      <input type="file" accept="image/jpeg,image/png,image/webp,image/gif,image/avif" data-avatar-file />
    </label>
    <p class="error" data-avatar-error hidden role="alert"></p>
  </fieldset>;
}

export function PageHeading(props) {
  return <header classList={{ 'page-head': true, wide: props.wide }}>
    <a class="crumb" href={props.back || '/'}>{props.label || 'На главную'}</a>
    <h1 classList={{ 'game-title': Boolean(props.avatar) }}>
      <Show when={props.avatar}><Portrait avatar={props.avatar} name={props.title} /></Show>
      <span>{props.title}</span>
    </h1>
    <Show when={props.lead}><p class="lede">{props.lead}</p></Show>
  </header>;
}

const Empty = props => <p class="small">{props.children}</p>;
const Link = props => <a class={'btn btn-' + (props.kind || 'secondary')} href={props.href}>{props.children}</a>;
const Button = props => <button type="button" class={'btn btn-' + (props.kind || 'secondary')}
  data-action={props.action} data-value={props.value ?? ''}>{props.children}</button>;
const Submit = props => <button class="btn btn-primary" type="submit">{props.children}</button>;
const Panel = props => <section class={'panel stack ' + (props.class || '')}><h2>{props.title}</h2>{props.children}</section>;
const Form = props => <form class="stack" data-submit={props.action}>{props.children}<p class="error" role="alert" hidden></p></form>;
const Lock = props => <span class="game-lock" aria-hidden="true">{props.open ? '🔓' : '🔒'}</span>;
const Copy = props => <Button action="copy" value={props.href}>{props.children}</Button>;
const Garland = () => <span class="button-garland" aria-hidden="true">
  <span></span><span></span><span></span><span></span><span></span><span></span><span></span><span></span>
</span>;

function Input(props) {
  return <label class="field">{props.label}
    <input name={props.name} value={props.value ?? ''} type={props.type || 'text'} required={props.required}
      readOnly={props.readOnly} maxLength={props.maxLength} autocomplete={props.autocomplete} placeholder={props.placeholder} inputmode={props.inputmode} />
  </label>;
}

const Area = props => <label class="field">{props.label}
  <textarea name={props.name} value={props.value ?? ''} maxLength={props.maxLength} placeholder={props.placeholder} />
</label>;

const Check = props => <label class="check">
  <input type="checkbox" name={props.name} checked={props.checked} />{props.children}
</label>;

function SafeText(props) {
  const parts = () => String(props.text ?? '').split(/(https?:\/\/[^\s<>"']+)/g);
  return <Index each={parts()}>{(part, index) => {
    if (index % 2 === 0) return part;
    const href = () => {
      try { return new URL(part()).href; } catch { return ''; }
    };
    return <Show when={href()} fallback={part()}>
      <a class="text-link" href={href()} target="_blank" rel="noopener noreferrer">{part()}</a>
    </Show>;
  }}</Index>;
}

function nextExchangeDate() {
  const year = new Intl.DateTimeFormat('en', { timeZone: 'Asia/Yekaterinburg', year: 'numeric' }).format(new Date());
  return String(Number(year) + 1) + '-01-01';
}

function formatBudget(value) {
  const numeric = value.trim().match(/^(?:₽\s*)?(\d[\d\s]*)(?:[,.](\d{1,2}))?\s*(?:₽|руб\.?)?$/i);
  if (!numeric) return value;
  const amount = Number(numeric[1].replace(/\s/g, '') + (numeric[2] ? '.' + numeric[2] : ''));
  if (!Number.isSafeInteger(Math.trunc(amount))) return value;
  return new Intl.NumberFormat('ru-RU', {
    style: 'currency', currency: 'RUB', minimumFractionDigits: 0, maximumFractionDigits: 2,
  }).format(amount);
}

function SettingsFields(props) {
  const settings = () => props.settings || {};
  const [selectedMode, setSelectedMode] = createSignal();
  const mode = () => selectedMode() ?? (settings().reciprocal ? 'reciprocal' : settings().circle === false ? 'random' : 'circle');
  return <>
    <Input label="Название игры" name="title" value={settings().title} maxLength={90} required placeholder="Например, Зимний обмен" />
    <PortraitPicker avatar={settings().avatar} name={settings().title} label="Аватарка игры" />
    <div class="two-fields">
      <Input label="Бюджет подарка, ₽" name="budget" value={settings().budget} maxLength={70} inputmode="decimal" placeholder="Например, 1 500" />
      <Input label="Дата обмена" name="date" value={settings().date ?? nextExchangeDate()} type="date" />
    </div>
    <div class="field">
      <Area label="Описание и правила обмена" name="rules" value={settings().rules} maxLength={2000} placeholder="Где и когда вручим подарки?" />
      <p class="small">Описание увидят все, у кого есть ссылка на приглашение.</p>
    </div>
    <label class="field">Режим жеребьёвки
      <select name="draw-mode" onChange={event => setSelectedMode(event.currentTarget.value)}>
        <option value="circle" selected={mode() === 'circle'}>Круговая жеребьёвка</option>
        <option value="reciprocal" selected={mode() === 'reciprocal'}>Взаимные пары</option>
        <option value="random" selected={mode() === 'random'}>Случайное распределение</option>
      </select>
    </label>
    <Show when={mode() === 'reciprocal'}>
      <p class="small">Участники дарят подарки друг другу внутри пары. Нужно чётное число участников.</p>
    </Show>
    <details class="line-section"><summary>Дополнительные настройки</summary>
      <Check name="address" checked={settings().address}>Запрашивать адрес для доставки</Check>
      <Area label="Вопросы для анкеты · до 10, по одному в строке" name="questions"
        value={(settings().questions || []).join('\n')} maxLength={1810} />
    </details>
  </>;
}

function CardFields(props) {
  const card = () => props.card ?? {};
  return <>
    <Input label="Имя" name="name" value={card().name} maxLength={70} required />
    <Show when={props.pickAvatar}><PortraitPicker avatar={card().avatar} name={card().name} /></Show>
    <Show when={!props.small}>
      <Area label="Пожелания" name="wishes" value={card().wishes} maxLength={2000} placeholder="Что вас порадует? Можно добавить ссылки." />
      <Show when={props.settings.address}>
        <Area label="Адрес доставки · виден организатору и вашему Санте" name="address" value={card().address} maxLength={600} />
      </Show>
      <Index each={props.settings.questions || []}>{(question, i) =>
        <Area label={question()} name={'q' + i} value={card().answers?.[i]} maxLength={500} />
      }</Index>
    </Show>
    <Show when={props.email !== null}><Input label="Email участника" name="email" type="email" value={props.email} maxLength={254} readOnly={props.member} required={props.small} /></Show>
  </>;
}

const CardStatus = props => <span class="card-status"><span aria-hidden="true">{props.filled ? '✓' : '○'}</span>
  {' '}{props.filled ? 'Заполнил карточку' : 'Карточка не заполнена'}
</span>;

function CardDetails(props) {
  return <>
    <div><strong>Пожелания</strong><p class="card-text"><Show when={props.card.wishes} fallback="Пожеланий пока нет.">
      <SafeText text={props.card.wishes} />
    </Show></p></div>
    <Show when={props.card.address}><div><strong>Адрес доставки</strong><p class="card-text">{props.card.address}</p></div></Show>
    <Index each={props.settings.questions || []}>{(question, i) =>
      <Show when={props.card.answers?.[i]}><div><strong>{question()}</strong><p class="card-text">{props.card.answers[i]}</p></div></Show>
    }</Index>
  </>;
}

export function RecipientCard(props) {
  return <article class="recipient-card">
    <div class="recipient-name">
      <Portrait avatar={props.recipient.avatar} name={props.recipient.name} hat />
      <div><p>Ваш подопечный</p><h2 tabindex="-1">{props.recipient.name}</h2></div>
    </div>
    <div class="recipient-details stack"><CardDetails card={props.recipient} settings={props.settings} /></div>
    <Show when={props.chatHref}><div><Link href={props.chatHref} kind="primary">Написать подопечному <Garland /></Link></div></Show>
  </article>;
}

function RecipientPreview(props) {
  return <div class="recipient-card recipient-preview">
    <div class="recipient-preview-art" aria-hidden="true">
      <div class="recipient-preview-name"><span></span><i></i></div>
      <div class="recipient-preview-wishes"><span></span><span></span><span></span></div>
    </div>
    <button type="button" class="btn btn-primary awaiting-reveal" data-action="reveal">
      Узнать подопечного <Show when={props.festive}><Garland /></Show>
    </button>
  </div>;
}

const Motion = props => <div innerHTML={props.markup} />;

function Otp() {
  return <label class="field">Код из письма
    <span class="otp-control">
      <input type="text" name="code" data-otp required inputmode="numeric" autocomplete="one-time-code"
        pattern="[0-9]{6}" maxLength={6} spellcheck="false" />
      <span class="otp-slots" aria-hidden="true"><For each={[0, 1, 2, 3, 4, 5]}>
        {index => <span class="otp-slot" classList={{ current: index === 0 }}></span>}
      </For></span>
    </span>
  </label>;
}

function Login(props) {
  const s = () => props.state;
  return <><PageHeading title="Вход по email" />
    <section class="panel single account-panel stack">
      <Switch fallback={<><p>Отправка кодов ещё не настроена.</p><div><Link href="/games">Мои игры</Link></div></>}>
        <Match when={s().account?.email}>
          <p class="account-email">{s().account.email}</p>
          <div class="actions"><Link href="/games" kind="primary">Мои игры</Link><Button action="account-logout" kind="quiet">Выйти</Button></div>
        </Match>
        <Match when={s().loginChallenge}>
          <Form action="verify-code"><p>Код отправлен на <strong class="account-email">{s().loginChallenge.email}</strong>.</p>
            <Otp/><div class="actions"><Submit>Войти</Submit><Button action="resend-code" kind="quiet">Отправить код снова</Button>
              <Button action="reset-login" kind="quiet">Изменить email</Button></div>
          </Form>
        </Match>
        <Match when={s().account?.mail}>
          <Form action="request-code">
            <Input label="Электронная почта" name="email" value={s().loginEmail} required type="email" autocomplete="email" maxLength={254} />
            <div><Submit>Получить код</Submit></div>
          </Form>
        </Match>
      </Switch>
    </section>
  </>;
}

function Profile(props) {
  const account = () => props.state.account;
  return <><PageHeading title="Мой профиль" label="Мои игры" back="/games" />
    <section class="panel single stack">
      <p class="account-email">{account().email}</p>
      <Show when={account().tree_moderator}>
        <div><Link href="/trees/moderation">Модерация ёлок</Link></div>
      </Show>
      <Form action="profile">
        <Input label="Имя" name="name" value={account().name} maxLength={70} autocomplete="nickname" />
        <PortraitPicker avatar={account().avatar} name={fullName(account())} />
        <div class="actions"><Submit>Сохранить профиль</Submit><Button action="account-logout" kind="quiet">Выйти</Button><Button action="logout-all" kind="danger">Выйти на всех устройствах</Button></div>
      </Form>
    </section>
  </>;
}

function NotificationSettings(props) {
  const prefs = () => props.state.account.notificationPreferences;
  return <><PageHeading title="Настройки уведомлений" label="Мой профиль" back="/profile" />
    <section class="panel single stack">
      <p>Настройки применяются к новым уведомлениям на сайте и по почте.</p>
      <Form action="notification-settings">
        <Check name="enabled" checked={prefs().enabled}>Все уведомления</Check>
        <fieldset class="notification-types" disabled={!prefs().enabled}>
          <legend class="visually-hidden">Виды уведомлений</legend>
          <Check name="messages" checked={prefs().messages}>Новые сообщения</Check>
          <Check name="previews" checked={prefs().previews}>Показывать автора и текст сообщения в письмах</Check>
          <Check name="draws" checked={prefs().draws}>Проведение жеребьёвки</Check>
          <Check name="tree_reviews" checked={prefs().tree_reviews}>Результаты модерации ёлок</Check>
        </fieldset>
        <div><Submit>Сохранить настройки</Submit></div>
      </Form>
    </section>
  </>;
}

function Create() {
  return <><PageHeading title="Создать игру" lead="Настройте обмен и отправьте участникам приглашение." />
    <div class="single panel"><Form action="create"><SettingsFields />
      <details class="line-section"><summary>Запланировать жеребьёвку</summary><ScheduleField /></details>
      <div><Submit>Создать игру</Submit></div>
    </Form></div>
  </>;
}

function Games(props) {
  return <><PageHeading title="Мои игры" />
    <section class="panel single stack">
      <Show when={props.state.games.length} fallback={<p>Здесь появятся созданные вами игры и приглашения.</p>}>
        <ul class="roster saved-games">
          <For each={props.state.games}>{item => <li><a class="saved-game" href={item.href}>
            <Portrait avatar={item.avatar} name={item.title} />
            <div><strong>{item.title}</strong><p class="small">
              {item.invitation ? 'Приглашение' : item.role === 'manage' ? 'Организатор' : 'Участник'}
              <Show when={item.participant}>{' · ' + item.participant}</Show>
            </p></div>
            <span class="saved-game-arrow" aria-hidden="true">→</span>
          </a></li>}</For>
        </ul>
      </Show>
      <div><Link href="/create" kind="primary">Создать игру</Link></div>
    </section>
  </>;
}

function exchangeDate(value) {
  const date = new Date(value + 'T12:00:00');
  return Number.isNaN(date.valueOf()) ? value : date.toLocaleDateString('ru-RU', { day: 'numeric', month: 'long', year: 'numeric' });
}

function GameInfo(props) {
  return <div class="stack">
    <Show when={props.settings.budget}><p><strong>Бюджет</strong>{'  '}{formatBudget(props.settings.budget)}</p></Show>
    <Show when={props.settings.date}><p><strong>Дата обмена</strong>{'  '}{exchangeDate(props.settings.date)}</p></Show>
    <Show when={props.settings.rules}><p class="card-text">{props.settings.rules}</p></Show>
  </div>;
}

const drawDate = new Intl.DateTimeFormat('ru-RU', {
  day: 'numeric', month: 'long', year: 'numeric', hour: '2-digit', minute: '2-digit', timeZoneName: 'short',
});

function ScheduledDrawTime(props) {
  const date = () => new Date(props.at * 1000);
  return <time datetime={date().toISOString()}>{drawDate.format(date())}</time>;
}

function ScheduledDraw(props) {
  return <Show when={props.at}><p><strong>Жеребьёвка запланирована</strong>{'  '}<ScheduledDrawTime at={props.at} /></p></Show>;
}

function ScheduleField(props) {
  return <div class="stack">
    <Input label="Дата и время жеребьёвки" name="draw-at" type="datetime-local" value={drawDateInput(props.at)} required={props.required} />
    <p class="small">По времени вашего устройства. Для жеребьёвки нужны хотя бы два участника.</p>
  </div>;
}

function GameHeading(props) {
  const s = () => props.state;
  const d = () => s().data;
  const title = () => <PageHeading title={d().settings.title} lead={drawStatus(props.play ? d().draw_published : d().drawn)}
    label="Мои игры" back="/games" wide={!props.play || !d().quick} avatar={d().settings.avatar} />;
  return <Show when={props.play ? d().can_manage : d().can_play} fallback={title()}>
    <div class="game-page-header">
      {title()}
      <div class="game-role-switch">
        <Link kind="primary" href={props.play ? managePath(s()) : playPath(s())}>{props.play ? 'Панель организатора' : 'Вернуться к участию'}</Link>
      </div>
    </div>
  </Show>;
}

function InvitationCountdown(props) {
  const seconds = () => Math.floor(Date.now() / 1000);
  const [now, setNow] = createSignal(seconds());
  const tick = () => setNow(seconds());
  const interval = setInterval(tick, 1000);
  document.addEventListener('visibilitychange', tick);
  onCleanup(() => {
    clearInterval(interval);
    document.removeEventListener('visibilitychange', tick);
  });
  const digits = createMemo(() => drawCountdown(props.at, now()));
  return <Show when={props.at > now()} fallback={<h2>Проверяем статус жеребьёвки…</h2>}>
    <h2>До жеребьёвки</h2>
    <div class="invite-timer" classList={{ 'long-countdown': digits()[0].length > 2 }} role="timer" aria-label="До жеребьёвки">
      <Index each={['дни', 'часы', 'минуты', 'секунды']}>{(unit, index) =>
        <span><b>{digits()[index]}</b>{unit()}</span>
      }</Index>
    </div>
    <p class="invite-schedule"><ScheduledDrawTime at={props.at} /></p>
  </Show>;
}

function InvitationDetails(props) {
  const settings = () => props.data.settings;
  return <section class="panel invite-details">
    <Show when={!props.data.drawn && props.data.draw_at}
      fallback={<h2>{props.data.drawn ? 'Жеребьёвка проведена' : 'Жеребьёвка ещё не проведена'}</h2>}>
      <InvitationCountdown at={props.data.draw_at} />
    </Show>
    <Show when={settings().budget || settings().date || settings().rules}>
      <div class="invite-terms">
        <Show when={settings().budget}><p>Бюджет подарка <strong>{formatBudget(settings().budget)}</strong></p></Show>
        <Show when={settings().date}><p>Обмен подарками <strong>{exchangeDate(settings().date)}</strong></p></Show>
        <Show when={settings().rules}><p class="card-text">{settings().rules}</p></Show>
      </div>
    </Show>
    {props.children}
  </section>;
}

function PersonalInvitation(props) {
  const d = () => props.state.data;
  return <div class="invite-page single">
    <PageHeading title={d().settings.title} avatar={d().settings.avatar}
      lead={d().cohost ? 'Вас пригласили стать соорганизатором' : 'Вас пригласили в игру'} />
    <InvitationDetails data={d()}>
      <p class="small">Приглашение для {props.state.account.email}</p>
      <div class="actions invite-actions">
        <Button kind="primary" action="accept-invitation">Принять приглашение <Garland /></Button>
        <Link href="/games">Позже</Link>
      </div>
    </InvitationDetails>
  </div>;
}

function Join(props) {
  const s = () => props.state;
  const d = () => s().data;
  const applying = () => s().route.panel === 'apply' && s().account?.email;
  return <div class="invite-page">
    <PageHeading title={d().settings.title} lead={applying() ? drawStatus(d().drawn) : 'Вас пригласили в игру'} avatar={d().settings.avatar} wide={!applying()} />
    <Show when={applying()} fallback={
      <div class="columns">
        <InvitationDetails data={d()}>
          <Show when={!d().drawn} fallback={<p>Приём участников завершён.</p>}>
            <div class="actions invite-actions"><Button action="join-start" kind="primary">Принять участие <Garland /></Button></div>
            <Show when={!s().account?.email}><p class="small">Для участия войдите по email</p></Show>
          </Show>
        </InvitationDetails>
        <Panel title={'Участники · ' + d().count}>
          <Show when={d().players.length} fallback={<Empty>Пока никто не присоединился.</Empty>}>
            <ul class="roster game-roster"><For each={d().players}>{name =>
              <li class="roster-name"><Portrait name={name} hat={d().drawn} /><strong>{name}</strong></li>
            }</For></ul>
          </Show>
        </Panel>
      </div>
    }>
      <div class="single stack"><Show when={!d().drawn} fallback={
        <Panel title="Приём участников завершён"><p>Попросите организатора прислать вашу личную ссылку.</p></Panel>
      }>
        <Panel title="Моя карточка">
          <ScheduledDraw at={d().draw_at} />
          <Form action="join"><CardFields settings={d().settings} card={s().account} email={null} pickAvatar /><div><Submit>Готово</Submit></div></Form>
        </Panel>
      </Show></div>
    </Show>
  </div>;
}

function PlayerBoard(props) {
  const s = () => props.state;
  const d = () => s().data;
  return <div class="stack player-board">
    <div class={d().drawn ? 'columns player-draw-layout' : 'stack'}>
      <section id="draw-info" class="panel stack">
        <h2>Жеребьёвка</h2><GameInfo settings={d().settings} />
        <ScheduledDraw at={d().draw_at} />
        <div><Link href={playPath(s(), 'chat/host')} kind="quiet">Написать организатору</Link></div>
        <Show when={d().draw_published && !d().drawn}><p class="small">Ваше письмо появится после распределения новых участников.</p></Show>
        <Show when={props.locked}><p>Откройте письмо, чтобы перейти в диалог с подопечным.</p></Show>
      </section>
      <Show when={d().drawn}>
        <div data-reveal-slot>
            <Switch fallback={<RecipientPreview festive={d().draw_published} />}>
            <Match when={s().revealing}><Motion markup={sealedLetter(true)} /></Match>
            <Match when={d().recipient}>
              <RecipientCard recipient={d().recipient} settings={d().settings} chatHref={playPath(s(), 'chat/recipient')} />
            </Match>
          </Switch>
        </div>
      </Show>
    </div>
    <Panel title="Участники" class="game-roster-panel">
      <ul class="roster game-roster">
        <For each={d().players}>{player => <li class="player-row">
          <div class="roster-name">
            <Portrait avatar={player.avatar} name={player.name} hat={d().draw_published} />
            <div><strong>{player.name}</strong><Show when={player.id === d().player_id}> <span class="roster-you">Вы</span></Show></div>
          </div>
          <CardStatus filled={player.filled} />
        </li>}</For>
      </ul>
    </Panel>
  </div>;
}

function Play(props) {
  const s = () => props.state;
  const d = () => s().data;
  const locked = () => s().route.panel === 'chat' && s().route.detail === 'recipient' && d().drawn && !d().recipient;
  const active = () => s().route.panel === 'card' ? 'card' : 'draw';
  return <><GameHeading state={s()} play />
    <Show when={!d().quick} fallback={<div class="single stack"><Switch fallback={<Motion markup={sealedLetter()} />}>
      <Match when={s().revealing}><Motion markup={sealedLetter(true)} /></Match>
      <Match when={d().recipient}><RecipientCard recipient={d().recipient} settings={d().settings} /></Match>
    </Switch></div>}>
      <nav class="tabs player-tabs" aria-label="Игра">
        <For each={[['draw', 'Жеребьёвка'], ['card', 'Моя карточка'], ['chat', 'Чат']]}>{([key, title]) =>
          <a class={'btn btn-' + (active() === key ? 'primary' : 'quiet')} href={playPath(s(), key)}
            aria-current={active() === key ? 'page' : undefined}>{title}</a>
        }</For>
      </nav>
      <Switch fallback={<PlayerBoard state={s()} locked={locked()} />}>
        <Match when={active() === 'card'}>
          <section id="my-card" class="panel single stack">
            <h2>Моя карточка</h2>
            <div class="roster-name"><Portrait avatar={d().card.avatar} name={d().card.name} hat={d().draw_published} />
              <div><strong>{d().card.name}</strong><div><CardStatus filled={d().filled} /></div></div>
            </div>
            <Form action="card"><CardFields settings={d().settings} card={d().card} email={null} pickAvatar />
              <div class="actions"><Submit>Готово</Submit><Button action="remove-self" kind="danger">Покинуть игру</Button></div>
            </Form>
          </section>
        </Match>
      </Switch>
    </Show>
  </>;
}

function ManagerRoster(props) {
  const s = () => props.state;
  const d = () => s().data;
  return <Show when={d().players.length} fallback={<Empty>Поделитесь приглашением или добавьте участника вручную.</Empty>}>
    <ul class="roster game-roster">
      <For each={d().players}>{player => {
        const mine = () => player.id === d().own_player_id;
        return <li class="player-row">
          <div class="roster-name"><Portrait avatar={player.card.avatar} name={player.card.name} hat={d().drawn} />
            <div><strong>{player.card.name}</strong><Show when={mine()}> <span class="roster-you">Вы</span></Show>
              <Show when={!d().quick}><div><CardStatus filled={player.filled} /></div>
                <Show when={player.revealed}><div class="small">Открыл результат</div></Show>
              </Show>
            </div>
          </div>
          <div class="actions">
            <Show when={mine()} fallback={<>
              <Show when={d().owner && !player.member && player.email}>
                <Show when={player.token}>
                  <Copy href={invitePath(s().route.slug, 'play', player.token)}>Копировать личное приглашение</Copy>
                  <Button action="revoke-invitation" kind="danger" value={player.id}>Отозвать приглашение</Button>
                </Show>
                <Button action="renew-invitation" kind="quiet" value={player.id}>Новая ссылка</Button>
              </Show>
              <Show when={!d().quick}><Link href={managePath(s(), 'chat/' + player.id)} kind="quiet">Чат</Link></Show>
              <Show when={d().mail && player.email && (player.token || player.member && player.assigned) && (!d().drawn || player.assigned)}>
                <Button action="mail" kind="quiet" value={player.id}>{player.assigned ? 'Отправить результат' : 'Отправить приглашение'}</Button>
              </Show>
              <Show when={d().mail && d().quick}><Button action="edit-player" kind="quiet" value={player.id}>{player.email ? 'Изменить email' : 'Указать email'}</Button></Show>
              <Show when={!d().quick && d().owner}><Button action="edit-player" kind="quiet" value={player.id}>Анкета</Button></Show>
            </>}>
              <Link href={playPath(s(), 'card')} kind="quiet">Моя карточка</Link>
              <Button action="remove-player" kind="danger" value={player.id}>Удалить себя</Button>
            </Show>
          </div>
        </li>;
      }}</For>
    </ul>
  </Show>;
}

function Pairs(props) {
  const reciprocal = () => props.state.data.settings.reciprocal;
  const entries = () => {
    const players = new Map(props.state.data.players.map(player => [player.id, player]));
    return Object.entries(props.pairs).map(([from, to]) => [players.get(Number(from)), players.get(to)])
      .filter(([a, b]) => a && b && (!reciprocal() || a.id < b.id));
  };
  const Member = p => <a class="pair-member" href={managePath(props.state, 'participant/' + p.player.id)}
    aria-label={'Профиль игрока ' + p.player.card.name}>
    <Portrait avatar={p.player.card.avatar} name={p.player.card.name} hat={props.state.data.drawn} /><span>{p.player.card.name}</span>
  </a>;
  return <Show when={entries().length} fallback={<Empty>Опубликованных пар пока нет.</Empty>}>
    <ul class="pairs-list"><For each={entries()}>{([from, to]) => <li>
      <Member player={from} /><span class="pair-arrow" aria-hidden="true">{reciprocal() ? '↔' : '→'}</span>
      <span class="visually-hidden">{reciprocal() ? 'обменивается подарками с' : 'дарит подарок'}</span><Member player={to} />
    </li>}</For></ul>
  </Show>;
}

function ParticipantProfile(props) {
  const s = () => props.state;
  const d = () => s().data;
  const player = () => d().owner && d().players.find(item => String(item.id) === s().route.detail);
  const back = () => managePath(s(), 'draw');
  return <Show when={player()} fallback={<PageHeading title="Профиль игрока недоступен" label="К жеребьёвке" back={back()} />}>
    {p => <><PageHeading title={p().card.name} lead={d().settings.title} label="К жеребьёвке" back={back()} />
      <section class="panel single stack participant-profile">
        <div class="roster-name"><Portrait avatar={p().card.avatar} name={p().card.name} hat={d().drawn} /><CardStatus filled={p().filled} /></div>
        <Show when={p().email}><p><strong>Email</strong> <span class="account-email">{p().email}</span></p></Show>
        <CardDetails card={p().card} settings={d().settings} />
      </section>
    </>}
  </Show>;
}

function PairsButton(props) {
  return <Button action="show-pairs" kind="quiet"><Lock open /><span>{props.open ? 'Скрыть пары' : 'Показать пары'}</span>
    <Show when={props.festive}><Garland /></Show>
  </Button>;
}

function DrawPanel(props) {
  const s = () => props.state;
  const d = () => s().data;
  const schedule = () => d().draw_schedule;
  return <Panel title="Жеребьёвка">
    <GameInfo settings={d().settings} />
    <Show when={d().drawn && d().pending}><p>Участников без пары: {d().pending}.</p></Show>
    <div><Show when={d().drawn} fallback={<div class="actions">
      <Button action="draw" kind="primary">Провести жеребьёвку</Button>
      <Copy href={invitePath(s().route.slug, 'join', d().lobby)}>Скопировать приглашение</Copy>
    </div>}>
      <div class="actions">
        <Show when={d().owner}><PairsButton open={s().shownPairs} festive /></Show>
        <Show when={d().pending}><Button action="late" kind="primary">Распределить новых</Button></Show>
        <Button action="reset" kind="danger">Сбросить результаты</Button>
      </div>
    </Show></div>
    <Show when={!d().drawn}>
      <Show when={schedule()?.error} fallback={<ScheduledDraw at={schedule()?.at} />}>
        <p class="error">Жеребьёвка на <ScheduledDrawTime at={schedule().at} /> не состоялась. {schedule().error}</p>
      </Show>
      <details class="line-section">
        <summary>{schedule() ? 'Изменить расписание' : 'Запланировать жеребьёвку'}</summary>
        <Form action="schedule-draw">
          <ScheduleField at={schedule()?.error ? null : schedule()?.at} required />
          <div class="actions">
            <Submit>{schedule() ? 'Сохранить дату' : 'Запланировать'}</Submit>
            <Show when={schedule()}><Button action="cancel-draw-schedule" kind="quiet">Отменить расписание</Button></Show>
          </div>
        </Form>
      </details>
    </Show>
    <Show when={s().shownPairs}><Pairs state={s()} pairs={s().shownPairs} /></Show>
    <Show when={d().owner && !d().drawn && d().players.length >= 2}>
      <details class="line-section" open={Boolean(s().proposed)}><summary>Ручные назначения и предпросмотр</summary>
        <Form action="preview">
          <For each={d().players}>{giver => <label class="field">{giver.card.name}
            <select name={'pin-' + giver.id}>
              <option value="">Назначить случайно</option>
              <For each={d().players.filter(p => p.id !== giver.id)}>{p =>
                <option value={p.id} selected={selected(p.id, s().proposed?.[giver.id])}>{p.card.name}</option>
              }</For>
            </select>
          </label>}</For>
          <div class="actions"><Submit>Заполнить пары</Submit>
            <Show when={s().proposed}><Button action="publish-preview">Опубликовать эти пары</Button></Show>
          </div>
        </Form>
        <Show when={s().proposed}><div class="stack"><h3>Предпросмотр</h3><Pairs state={s()} pairs={s().proposed} /></div></Show>
      </details>
    </Show>
  </Panel>;
}

function GameAccess(props) {
  const s = () => props.state;
  const access = () => s().data;
  return <>
    <Panel title="Настройки игры"><Form action="settings"><SettingsFields settings={access().settings} /><div><Submit>Сохранить настройки</Submit></div></Form></Panel>
    <Panel title="Доступ организатора">
      <p class="small">Сохраните ссылку для управления с другого устройства.</p>
      <div class="actions"><Copy href={managePath(s())}>Скопировать ссылку игры</Copy></div>
      <Show when={access().owner}>
        <h3>Соорганизаторы</h3>
        <For each={access().cohosts}>{host => <div class="actions">
          <span>{host.email || 'Старое приглашение'}</span>
          <Show when={host.pending}><Copy href={invitePath(s().route.slug, 'manage', host.key)}>Копировать приглашение</Copy></Show>
          <Button action="remove-cohost" kind="danger" value={host.key}>Отозвать</Button>
        </div>}</For>
        <Show when={access().cohosts.length < 2}>
          <Form action="add-host">
            <Input type="email" name="email" label="Email соорганизатора" required maxLength={254} />
            <div><Submit>Создать ссылку соорганизатора</Submit></div>
          </Form>
        </Show>
      </Show>
    </Panel>
  </>;
}

const timestamp = (at, options) => new Date(at * 1000).toLocaleString('ru-RU', options);

function ManagePlayers(props) {
  const s = () => props.state;
  const d = () => s().data;
  const editor = () => d().players.find(p => p.id === s().editId);
  return <>
    <Panel title="Участники" class="game-roster-panel"><ManagerRoster state={s()} /></Panel>
    <Show when={editor()} keyed>{player =>
      <Panel title={'Анкета · ' + player.card.name} class="edit-panel">
        <Form action="edit-player">
          <CardFields settings={d().settings} card={player.card} email={player.email} member={player.member} pickAvatar />
          <div class="actions"><Submit>Сохранить анкету</Submit><Button action="edit-player" kind="quiet">Закрыть анкету</Button>
            <Button action="remove-player" kind="danger" value={player.id}>Удалить участника</Button>
          </div>
        </Form>
      </Panel>
    }</Show>
    <Show when={d().owner}><details class="panel add-player"><summary>Добавить участника</summary>
      <Form action="add"><CardFields settings={d().settings} small /><div><Submit>Добавить карточку</Submit></div></Form>
    </details></Show>
  </>;
}

function QuickManage(props) {
  const s = () => props.state;
  const d = () => s().data;
  const editor = () => d().players.find(p => p.id === s().editId);
  return <><GameHeading state={s()} /><div class="columns">
    <div class="stack">
      <Show when={editor()} keyed>{player => <Panel title={'Email · ' + player.card.name} class="edit-panel">
        <Form action="quick-email"><Input label="Email для результата" name="email" type="email" value={player.email} maxLength={254} />
          <div class="actions"><Submit>Сохранить email</Submit><Button action="edit-player" kind="quiet">Закрыть</Button></div>
        </Form>
      </Panel>}</Show>
      <Panel title="Личные ссылки"><ManagerRoster state={s()} /></Panel>
    </div>
    <div class="stack">
      <Panel title="Жеребьёвка"><GameInfo settings={d().settings} /><p>Отправьте каждому участнику его личную ссылку.</p>
        <div><PairsButton open={s().shownPairs} /></div>
        <Show when={s().shownPairs}><Pairs state={s()} pairs={s().shownPairs} /></Show>
      </Panel>
      <Panel title="Доступ организатора"><div><Copy href={managePath(s())}>Скопировать ссылку игры</Copy></div></Panel>
    </div>
  </div></>;
}

function Manage(props) {
  const s = () => props.state;
  const d = () => s().data;
  const nav = () => [
    ['draw', 'Жеребьёвка'], ['chat', 'Чат'],
    ['settings', 'Настройки'], ...(d().owner ? [['history', 'История']] : []),
  ];
  const active = () => nav().some(([key]) => key === s().tab) ? s().tab : 'draw';
  return <Switch>
    <Match when={s().route.panel === 'participant'}><ParticipantProfile state={s()} /></Match>
    <Match when={d().quick}><QuickManage state={s()} /></Match>
    <Match when={true}><GameHeading state={s()} />
      <nav class="tabs" aria-label="Управление игрой">
        <Index each={nav()}>{item =>
          <Show when={item()[0] !== 'chat'} fallback={<Link href={managePath(s(), 'chat')} kind="quiet">Чат</Link>}>
            <button type="button" class={'btn btn-' + (active() === item()[0] ? 'primary' : 'quiet')}
              data-action="tab" data-value={item()[0]} aria-pressed={active() === item()[0] ? 'true' : 'false'}>
              <Show when={item()[0] === 'history'}><Lock /></Show><span>{item()[1]}</span>
            </button>
          </Show>
        }</Index>
      </nav>
      <div class="stack game-board">
        <Switch fallback={<><DrawPanel state={s()} /><ManagePlayers state={s()} /></>}>
          <Match when={active() === 'settings'}><GameAccess state={s()} /></Match>
          <Match when={active() === 'history' && d().owner}><Panel title="История игры">
            <ul class="event-list"><For each={d().events}>{event => <li>
              <span class="history-label">{event.text}</span>
              <time class="small" datetime={new Date(event.at * 1000).toISOString()}>
                {timestamp(event.at, {day:'numeric', month:'short', hour:'2-digit', minute:'2-digit'})}
              </time>
            </li>}</For></ul>
          </Panel></Match>
        </Switch>
      </div>
    </Match>
  </Switch>;
}

function ChatPortrait(props) {
  return <Show when={props.contact.key === 'santa'} fallback={<Portrait avatar={props.contact.avatar} name={props.contact.name} />}>
    <span class="portrait portrait-santa" aria-hidden="true"><img class="portrait-photo" src="/assets/santa-avatar.webp" width="256" height="359" alt="" /></span>
  </Show>;
}

const chatDay = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'long', year: 'numeric' });

function localDay(at) {
  const date = new Date(at * 1000);
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const day = String(date.getDate()).padStart(2, '0');
  return `${date.getFullYear()}-${month}-${day}`;
}

function ChatMessage(props) {
  const message = () => props.message;
  const group = () => props.contact.key === 'group';
  const face = () => group() ? { name: message().label, avatar: message().avatar }
    : message().mine ? props.mine : props.contact;
  const status = () => !message().read ? 'Отправлено'
    : group() ? 'Прочитал хотя бы один участник' : 'Прочитано';
  return <article class="chat-line" classList={{ mine: message().mine }}>
    <Show when={face()}><ChatPortrait contact={face()} /></Show>
    <div class="chat-message">
      <Show when={group()}><strong class="chat-author">{message().label}</strong></Show>
      <Show when={message().image}>{image => {
        const url = () => '/api/chat/images/' + image().id;
        return <a class="chat-image" href={url()} target="_blank" rel="noopener" aria-label="Открыть фотографию">
          <img src={url()} width={image().width} height={image().height} alt="Фотография в сообщении" loading="lazy" decoding="async" />
        </a>;
      }}</Show>
      <Show when={message().text}><p><SafeText text={message().text} /></p></Show>
      <div class="chat-meta"><time datetime={new Date(message().at * 1000).toISOString()}>
        {timestamp(message().at, {hour:'2-digit', minute:'2-digit'})}
      </time>
      <Show when={message().mine}>
        <span class="chat-receipt" classList={{ 'is-read': message().read }} role="img" aria-label={status()} title={status()}>
          <span aria-hidden="true">✓</span><Show when={message().read}><span aria-hidden="true">✓</span></Show>
        </span>
      </Show></div>
    </div>
  </article>;
}

function Messages(props) {
  const groups = createMemo(() => {
    const groups = [];
    for (const message of props.messages.items ?? []) {
      const day = localDay(message.at);
      if (groups.at(-1)?.day !== day) groups.push({ day, at: message.at, items: [] });
      groups.at(-1).items.push(message);
    }
    return groups;
  });
  return <Switch>
    <Match when={props.messages.error}>{props.messages.error}</Match>
    <Match when={!props.messages.items}>
      <div class="chat-skeleton" role="status" aria-label="Загружаются сообщения">
        <span class="skeleton"></span><span class="skeleton"></span><span class="skeleton"></span>
      </div>
    </Match>
    <Match when={!groups().length}><Empty>Сообщений пока нет.</Empty></Match>
    <Match when={true}><Index each={groups()}>{group =>
      <div class="chat-day-group">
        <time class="chat-day" datetime={group().day}>{chatDay.format(group().at * 1000)}</time>
        <Index each={group().items}>{message => <ChatMessage message={message()} contact={props.contact} mine={props.mine} />}</Index>
      </div>
    }</Index></Match>
  </Switch>;
}

function ChatComposer(props) {
  const [photo, setPhoto] = createSignal();
  const [preparing, setPreparing] = createSignal(false);
  const [error, setError] = createSignal('');
  let version = 0;
  onCleanup(() => { version += 1; });

  function clearPhoto() {
    version += 1;
    setPhoto(undefined);
    setPreparing(false);
    setError('');
  }

  async function pickPhoto(event) {
    const input = event.currentTarget;
    const [file] = input.files;
    input.value = '';
    if (!file) return;
    clearPhoto();
    const current = version;
    if (file.size > 25 * 1024 * 1024) {
      setError('Выберите фото размером до 25 МБ.');
      return;
    }
    setPreparing(true);
    try {
      const jpeg = await makeJpeg(file, 1_900_000);
      if (current !== version) return;
      if (!jpeg.startsWith('data:image/jpeg;base64,') || jpeg.length > 1_900_000) {
        setError('Фотография слишком большая. Выберите другой файл.');
      } else {
        setPhoto({ jpeg, name: file.name });
      }
    } catch {
      if (current === version) setError('Не удалось открыть фотографию.');
    } finally {
      if (current === version) setPreparing(false);
    }
  }

  return <form class="stack" data-submit="chat" onReset={clearPhoto}>
    <Show when={photo()}>{image => <div class="chat-image-draft">
      <img src={image().jpeg} width="48" height="48" alt="Предпросмотр вложения" />
      <span>{image().name}</span>
      <button type="button" class="btn btn-quiet" aria-label="Убрать фотографию" onClick={clearPhoto}>×</button>
    </div>}</Show>
    <Show when={preparing()}><span class="skeleton chat-image-preparing" role="status" aria-label="Подготавливается фотография"></span></Show>
    <Show when={error()}><p class="error" role="alert">{error()}</p></Show>
    <input type="hidden" name="photo" value={photo()?.jpeg || ''} />
    <div class="chat-compose">
      <label class="btn btn-quiet chat-attach" title="Прикрепить фотографию">
        <span class="visually-hidden">Прикрепить фотографию</span>
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="3" y="4" width="18" height="16" rx="2" /><path d="m4 16 5-5 4 4 2-2 5 5" /><circle cx="16" cy="9" r="1" />
        </svg>
        <input type="file" accept="image/*,.heic,.heif" onChange={pickPhoto} disabled={preparing()} />
      </label>
      <label><span class="visually-hidden">Сообщение</span>
        <textarea name="message" rows="1" maxLength={3000} placeholder={props.group ? 'Сообщение для всех' : 'Сообщение'} required={!photo()} />
      </label>
      <button type="submit" class="btn btn-primary" disabled={preparing()}>Отправить</button>
    </div>
    <p class="error" data-form-error role="alert" hidden></p>
  </form>;
}

function Chat(props) {
  const s = () => props.state;
  const contact = () => s().contacts.find(item => item.key === s().activeChat);
  const mine = () => s().route.name === 'manage'
    ? { avatar: s().account?.avatar, name: s().account?.name || 'Организатор' }
    : s().activeChat === 'recipient' ? null : s().data.card;
  const typing = key => props.activity[key]?.typing;
  const typingText = key => key === 'group' ? 'Кто-то печатает…' : 'Печатает…';
  let page;
  onMount(() => {
    const viewport = window.visualViewport;
    const resize = () => {
      page.style.setProperty('--chat-height', viewport.height + 'px');
      page.style.setProperty('--chat-top', viewport.offsetTop + 'px');
    };
    if (viewport) {
      resize();
      viewport.addEventListener('resize', resize);
      viewport.addEventListener('scroll', resize);
      onCleanup(() => {
        viewport.removeEventListener('resize', resize);
        viewport.removeEventListener('scroll', resize);
      });
    }
    page.querySelector('[aria-pressed=true]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  });
  return <section class="chat-page" ref={page}>
    <header class="chat-title">
      <a href={gamePath(s().route.slug, s().route.name)}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 12H4m7-7-7 7 7 7"/></svg>
        К игре
      </a>
      <h1><span class="visually-hidden">Чат · </span>{s().data.settings.title}</h1>
    </header>
    <div class="dialog-layout">
      <nav class="chat-contacts" aria-label="Диалоги"><Index each={s().contacts}>{item =>
        <button type="button" data-action="chat-select" data-value={item().key} aria-pressed={item().key === s().activeChat ? 'true' : 'false'}>
          <ChatPortrait contact={item()} />
          <span class="chat-contact-copy">
            <span class="chat-contact-name">{item().name}</span>
            <Show when={typing(item().key)}><span class="chat-contact-typing">{typingText(item().key)}</span></Show>
          </span>
          <Show when={props.activity[item().key]?.unread}><span class="chat-unread" role="img" aria-label="Новое сообщение" /></Show>
        </button>
      }</Index></nav>
      <Show when={contact()} fallback={<p class="chat-unavailable">Диалог недоступен. Выберите другой чат.</p>}>
        <div class="chat-thread">
          <header class="chat-header"><ChatPortrait contact={contact()} />
            <div class="chat-header-name"><h2>{contact().name}</h2>
              <p role="status"><Switch fallback={contact().detail}>
                <Match when={props.offline}>Восстанавливаем соединение…</Match>
                <Match when={typing(contact().key)}><span class="chat-typing">{typingText(contact().key)}</span></Match>
              </Switch></p>
            </div>
          </header>
          <div id="chat-log" class="chat-log" role="log"><Messages messages={props.messages} contact={contact()} mine={mine()} /></div>
          <div class="chat-bottom"><Show when={contact().key} keyed><ChatComposer group={contact().key === 'group'} /></Show></div>
        </div>
      </Show>
    </div>
  </section>;
}

const pages = {
  chat: Chat,
  loading: () => <div class="page-skeleton single stack" role="status" aria-label="Страница загружается">
    <div class="page-skeleton-heading" aria-hidden="true"><span class="skeleton"></span><span class="skeleton"></span></div>
    <div class="panel stack" aria-hidden="true">
      <span class="skeleton skeleton-line"></span><span class="skeleton skeleton-line"></span><span class="skeleton skeleton-line"></span>
    </div>
  </div>,
  status: props => <><PageHeading {...props.state.status}/>
    <Show when={props.state.status.href}><div class="single"><Link href={props.state.status.href}>{props.state.status.action}</Link></div></Show>
  </>,
  invitation: PersonalInvitation,
  login: Login, profile: Profile, settings: NotificationSettings, create: Create, games: Games, join: Join, play: Play, manage: Manage,
  trees: TreeGallery, 'trees/upload': TreeUpload, 'trees/mine': MyTrees, 'trees/moderation': ModerateTrees,
  'trees/home': TreeHomeEditor,
  results: props => <PageHeading title={props.state.data.title} lead="Попросите организатора прислать вашу личную ссылку, чтобы открыть письмо." />,
  privacy: () => <><PageHeading title="Приватность" /><div class="panel single stack">
    <p>Для участия нужен вход по email. Созданные игры и игры, в которых вы участвуете, появляются в разделе «Мои игры».</p>
    <p>Аватарку из игры видят её участники и организаторы. В настройках можно скрыть текст сообщений в письмах.</p>
    <p>Личное приглашение действует семь дней и привязано к email. Отправляйте личное приглашение только адресату, которому оно предназначено. Адрес доставки видят ваш Тайный Санта и организатор, если в игре включена эта опция.</p>
    <p>Одобренные фотографии ёлок, указанные город и страна видны всем. GPS считывается в браузере для подсказки города. Перед сохранением фото метаданные удаляются.</p>
    <p>На главной и в витрине ёлок Яндекс Метрика собирает статистику посещений и кликов. Вебвизор записывает взаимодействие с публичным содержимым этих страниц.</p>
  </div></>,
  packing: props => <><PageHeading title="Карточка сохранена" /><div class="single"><Motion markup={packingLetter(props.state.face)} /></div></>,
};

export function Screen(props) {
  return <Dynamic component={pages[props.state.name]} state={props.state} messages={props.messages} activity={props.activity} offline={props.offline} />;
}

export function AccountControls(props) {
  const pending = () => props.account === undefined;
  return <>
    <span class="profile-placeholder" role="status" aria-label="Проверяем вход в аккаунт" hidden={!pending()}><span class="skeleton"></span></span>
    <details class="notification-menu" hidden={!props.account?.email}>
      <summary aria-label={props.alerts.unread ? 'Уведомления · непрочитанных ' + props.alerts.unread : 'Уведомления'}>
        <span class="notification-bell" aria-hidden="true"><span></span></span>
        <span class="notification-count" hidden={!props.alerts.unread}>{props.alerts.unread > 99 ? '99+' : props.alerts.unread}</span>
      </summary>
      <div class="notification-panel">
        <div class="notification-heading"><strong>Уведомления</strong>
          <button type="button" class="notification-read-all" hidden={!props.alerts.unread}>Прочитать все</button>
        </div>
        <div class="notification-items">
          <Show when={props.alerts.items.length} fallback={<p class="notification-empty">Пока нет уведомлений.</p>}>
            <Index each={props.alerts.items}>{item => <a class="notification-card" classList={{ unread: !item().seen }}
              href={item().href} data-notice={item().id}><strong>{item().title}</strong><span>{item().detail}</span></a>}</Index>
          </Show>
        </div>
        <a class="notification-settings" href="/settings">Настройки уведомлений</a>
      </div>
    </details>
    <details class="profile-menu" hidden={pending()} classList={{ 'is-signed-in': Boolean(props.account?.email) }}>
      <summary aria-label={props.account?.email ? 'Меню профиля' : undefined}>
        <span id="nav-portrait" hidden={!props.account?.email}><Show when={props.account?.email}>
          <Portrait avatar={props.account.avatar} name={fullName(props.account)} />
        </Show></span><span class="profile-toggle-label">{pending() ? '' : props.account?.email ? 'Профиль' : 'Войти'}</span>
      </summary>
      <nav id="profile-links" aria-label="Аккаунт">
        <a href={props.account?.email ? '/profile' : '/login'}>{props.account?.email ? 'Мой профиль' : 'Войти'}</a>
        <a href="/games">Мои игры</a><a href="/settings" hidden={!props.account?.email}>Настройки</a>
        <Show when={props.account?.email}><a href="/trees/mine">Мои фото ёлок</a></Show>
        <Show when={props.account?.tree_moderator}><a href="/trees/moderation">Модерация ёлок</a></Show>
        <Show when={props.account?.email}>
          <button type="button" class="profile-logout" data-action="account-logout">
            <svg class="profile-logout-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"
              stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M10 4H5a1 1 0 0 0-1 1v14a1 1 0 0 0 1 1h5m5-12 4 4-4 4m4-4H9" />
            </svg>
            Выйти
          </button>
        </Show>
      </nav>
    </details>
  </>;
}
