import { createEffect, createSignal, onCleanup, onMount } from 'solid-js';

const viewports = { desktop: { width: 1440, height: 900 }, phone: { width: 390, height: 844 } };

export function TreeHomePreview(props) {
  const [device, setDevice] = createSignal(matchMedia('(max-width: 720px)').matches ? 'phone' : 'desktop');
  const [available, setAvailable] = createSignal(0);
  const [ready, setReady] = createSignal(false);
  const viewport = () => viewports[device()];
  const scale = () => Math.min(1, available() / viewport().width);
  let frame;
  let stage;
  let revision = 0;

  onMount(() => {
    const observer = new ResizeObserver(entries => setAvailable(entries[0].contentRect.width));
    observer.observe(stage);

    const receive = event => {
      if (event.origin !== location.origin || event.source !== frame.contentWindow) return;
      if (event.data?.type === 'tree-preview-ready') setReady(true);
      if (event.data?.type === 'tree-preview-rendered' && event.data.revision === revision) {
        props.onResult(event.data.ok);
      }
    };
    window.addEventListener('message', receive);
    const timeout = setTimeout(() => {
      if (!ready()) props.onResult(false);
    }, 10_000);
    onCleanup(() => {
      observer.disconnect();
      window.removeEventListener('message', receive);
      clearTimeout(timeout);
    });
  });

  createEffect(() => {
    const tree = props.tree;
    if (!ready()) return;
    props.onLoading();
    frame.contentWindow.postMessage({ type: 'tree-preview-show', tree, revision: ++revision }, location.origin);
  });

  return <section class="tree-preview-panel" aria-label="Предпросмотр главной">
    <div class="tree-preview-devices" role="group" aria-label="Размер экрана">
      <button type="button" class="btn btn-quiet" aria-pressed={device() === 'desktop'} onClick={() => setDevice('desktop')}>Компьютер</button>
      <button type="button" class="btn btn-quiet" aria-pressed={device() === 'phone'} onClick={() => setDevice('phone')}>Телефон</button>
    </div>
    <div class="tree-preview-stage" ref={stage}>
      <div class="tree-preview-viewport" style={{
        width: viewport().width * scale() + 'px',
        height: viewport().height * scale() + 'px',
      }}>
        <iframe ref={frame} src="/trees/preview" title="Первый экран главной с выбранной ёлкой" tabindex="-1"
          width={viewport().width} height={viewport().height} style={{ transform: 'scale(' + scale() + ')' }} />
      </div>
    </div>
  </section>;
}

export function previewTreeInFrame(showTree) {
  document.body.classList.add('tree-preview');
  document.querySelector('#home').inert = true;
  document.querySelector('.topbar').inert = true;
  if (window.parent === window) return;

  window.addEventListener('message', async event => {
    if (event.origin !== location.origin || event.source !== window.parent || event.data?.type !== 'tree-preview-show') return;
    const { tree, revision } = event.data;
    const ok = await showTree(tree).catch(() => false);
    window.parent.postMessage({ type: 'tree-preview-rendered', revision, ok }, location.origin);
  });
  window.parent.postMessage({ type: 'tree-preview-ready' }, location.origin);
}
