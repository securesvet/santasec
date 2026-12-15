export const legacyPath = (role, token) => '/#/' + role + '/' + token;

export const validGameSlug = slug => typeof slug === 'string' && /^[a-z0-9-]+$/.test(slug);

export function gamePath(slug, role, panel = '') {
  if (!validGameSlug(slug)) throw new Error('Не удалось определить адрес игры.');
  const path = '/game/' + slug + '/' + role;
  if (panel === 'chat' || panel.startsWith('chat/')) return path + '/' + panel;
  return path + (panel ? '#' + panel : '');
}

export function invitePath(slug, role, token) {
  return '/game/' + encodeURIComponent(slug) + '#/' + role + '/' + token;
}
