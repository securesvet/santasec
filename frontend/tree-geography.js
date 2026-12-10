import { gps } from 'exifr';

let cities;

function loadCities() {
  cities ??= fetch('/assets/tree-cities.json.gz').then(response => {
    if (!response.ok) throw new Error('Справочник городов недоступен.');
    return response.json();
  }).catch(error => {
    cities = undefined;
    throw error;
  });
  return cities;
}

const radians = degrees => degrees * Math.PI / 180;

export async function locateTree(file) {
  const location = await gps(file).catch(() => undefined);
  const { latitude, longitude } = location || {};
  if (!Number.isFinite(latitude) || !Number.isFinite(longitude) || Math.abs(latitude) > 90 || Math.abs(longitude) > 180) {
    return null;
  }

  const latitudeRadians = radians(latitude);
  let nearest = null;
  let closest = Math.sin(25 / (2 * 6371)) ** 2;
  for (const [name, lat, lng, country] of await loadCities()) {
    if (Math.abs(lat - latitude) > .23) continue;
    const distance = Math.sin(radians(lat - latitude) / 2) ** 2
      + Math.cos(latitudeRadians) * Math.cos(radians(lat)) * Math.sin(radians(lng - longitude) / 2) ** 2;
    if (distance < closest) {
      closest = distance;
      nearest = { city: name, country };
    }
  }
  return nearest;
}
