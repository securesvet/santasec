export function drawDateInput(at) {
  if (!at) return '';
  const date = new Date(at * 1000);
  const pad = number => String(number).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function readDrawDate(value, savedAt) {
  if (!value) return null;
  if (savedAt && drawDateInput(savedAt) === value) return savedAt;
  const at = new Date(value).valueOf() / 1000;
  if (!Number.isSafeInteger(at) || drawDateInput(at) !== value) {
    throw new Error('Укажите дату и время по календарю вашего устройства.');
  }
  return at;
}

export function drawCountdown(at, now) {
  const seconds = Math.max(0, at - now);
  return [
    Math.floor(seconds / 86400),
    Math.floor(seconds / 3600) % 24,
    Math.floor(seconds / 60) % 60,
    seconds % 60,
  ].map(part => String(part).padStart(2, '0'));
}
