import { env, InferenceSession, Tensor } from 'onnxruntime-web/wasm';
import runtime from 'onnxruntime-web/ort-wasm-simd-threaded.mjs?url';
import wasm from 'onnxruntime-web/ort-wasm-simd-threaded.wasm?url';

const side = 320;
const pixelCount = side * side;
const fullFrame = { left: 0, top: 0, width: 1, height: 1 };
let inference;

function session() {
  env.wasm.numThreads = 1;
  env.wasm.wasmPaths = {
    mjs: new URL(runtime, location.origin).href,
    wasm: new URL(wasm, location.origin).href,
  };
  inference ??= InferenceSession.create('/assets/u2netp.onnx', { executionProviders: ['wasm'] }).catch(error => {
    inference = undefined;
    throw error;
  });
  return inference;
}

function canvas(width, height) {
  const element = document.createElement('canvas');
  element.width = width;
  element.height = height;
  return element.getContext('2d', { willReadFrequently: true });
}

function readTensor(photo, crop) {
  const context = canvas(side, side);
  context.drawImage(photo, crop.left * photo.naturalWidth, crop.top * photo.naturalHeight,
    crop.width * photo.naturalWidth, crop.height * photo.naturalHeight, 0, 0, side, side);
  const { data } = context.getImageData(0, 0, side, side);
  const means = [.485, .456, .406];
  const deviations = [.229, .224, .225];
  const channels = new Float32Array(pixelCount * 3);
  let maximum = 1;
  for (let pixel = 0; pixel < pixelCount; pixel++) {
    maximum = Math.max(maximum, data[pixel * 4], data[pixel * 4 + 1], data[pixel * 4 + 2]);
  }
  for (let channel = 0; channel < 3; channel++) {
    for (let pixel = 0; pixel < pixelCount; pixel++) {
      channels[channel * pixelCount + pixel] = (data[pixel * 4 + channel] / maximum - means[channel]) / deviations[channel];
    }
  }
  return new Tensor('float32', channels, [1, 3, side, side]);
}

function maskFromOutput(data) {
  let min = Infinity;
  let max = -Infinity;
  for (const value of data) {
    min = Math.min(min, value);
    max = Math.max(max, value);
  }
  const alpha = new Uint8ClampedArray(pixelCount);
  if (!(max > min)) return alpha;
  for (let index = 0; index < pixelCount; index++) {
    const confidence = (data[index] - min) / (max - min);
    alpha[index] = (confidence - .2) / .6 * 255;
  }
  return alpha;
}

function alphaCanvas(alpha) {
  const mask = canvas(side, side);
  const pixels = mask.createImageData(side, side);
  for (let index = 0; index < alpha.length; index++) pixels.data[index * 4 + 3] = alpha[index];
  mask.putImageData(pixels, 0, 0);
  return mask.canvas;
}

function positionMask(alpha, crop) {
  const full = canvas(side, side);
  full.drawImage(alphaCanvas(alpha), crop.left * side, crop.top * side, crop.width * side, crop.height * side);
  const { data } = full.getImageData(0, 0, side, side);
  return Uint8ClampedArray.from(alpha, (_, index) => data[index * 4 + 3]);
}

function restrictMask(alpha, crop) {
  const right = crop.left + crop.width;
  const bottom = crop.top + crop.height;
  return Uint8ClampedArray.from(alpha, (value, index) => {
    const x = (index % side + .5) / side;
    const y = (Math.floor(index / side) + .5) / side;
    const edge = Math.min(x - crop.left, right - x, y - crop.top, bottom - y);
    return value * Math.max(0, Math.min(1, edge * side / 3));
  });
}

function maskFocus(alpha) {
  let foreground = 0;
  let xSum = 0;
  for (let index = 0; index < alpha.length; index++) {
    if (alpha[index] < 128) continue;
    foreground++;
    xSum += index % side;
  }
  return foreground >= pixelCount * .01 && foreground <= pixelCount * .9 ? xSum / foreground / side : null;
}

function preview(photo, mask) {
  const width = photo.naturalWidth;
  const height = photo.naturalHeight;
  const context = canvas(width, height);
  context.drawImage(photo, 0, 0, width, height);
  context.globalCompositeOperation = 'destination-in';
  context.drawImage(mask, 0, 0, width, height);
  const pixels = context.getImageData(0, 0, width, height);
  for (let index = 3; index < pixels.data.length; index += 4) {
    pixels.data[index] = pixels.data[index] >= 128 ? 255 : 0;
  }
  context.putImageData(pixels, 0, 0);
  return context.canvas.toDataURL('image/webp', .94);
}

async function inferMask(model, photo, crop) {
  const input = readTensor(photo, crop);
  const name = model.outputNames[0];
  let output;
  try {
    const results = await model.run({ [model.inputNames[0]]: input }, [name]);
    output = results[name];
    return maskFromOutput(output.data);
  } finally {
    input.dispose();
    output?.dispose();
  }
}

export async function segmentTree(url, crop) {
  const photo = new Image();
  photo.src = url;
  const [model] = await Promise.all([session(), photo.decode()]);
  let alpha = await inferMask(model, photo, crop || fullFrame);
  if (crop) {
    alpha = positionMask(alpha, crop);
    if (maskFocus(alpha) === null) alpha = restrictMask(await inferMask(model, photo, fullFrame), crop);
  }
  const focus = maskFocus(alpha);
  if (focus === null) throw new Error('Не удалось выделить ёлку.');

  let bytes = '';
  for (let start = 0; start < alpha.length; start += 8192) {
    bytes += String.fromCharCode(...alpha.subarray(start, start + 8192));
  }
  const mask = alphaCanvas(alpha);
  return { mask: btoa(bytes), focus, preview: preview(photo, mask) };
}
