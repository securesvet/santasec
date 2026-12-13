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

export async function makeJpeg(file, maxLength = Infinity) {
  const bitmap = await decodePhoto(file);
  try {
    const scale = Math.min(1, 1600 / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const context = canvas.getContext('2d', { alpha: false });
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    const jpeg = canvas.toDataURL('image/jpeg', .88);
    return jpeg.length <= maxLength ? jpeg : canvas.toDataURL('image/jpeg', .64);
  } finally {
    bitmap.close?.();
  }
}
