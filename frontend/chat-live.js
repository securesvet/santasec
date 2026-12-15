// One authenticated stream per open chat page, shared by its dialogs.
// Re-read through the normal API on reconnect so missed events are harmless.
export function connectChat(slug, role, sync, receive, setOffline) {
  let stream;
  let fallback;
  function disconnected() {
    setOffline(true);
    fallback ??= setInterval(() => {
      sync();
      // EventSource retries network errors itself, but stops on an HTTP error.
      if (stream && stream.readyState === EventSource.CLOSED) open();
    }, 8000);
  }
  function open() {
    if (!window.EventSource) return disconnected();
    stream = new EventSource('/api/chat/events/' + slug + '/' + role);
    stream.onopen = () => {
      clearInterval(fallback);
      fallback = undefined;
      setOffline(false);
      sync();
    };
    stream.onmessage = event => {
      const update = JSON.parse(event.data);
      if (update.kind === 'sync') sync();
      else receive(update);
    };
    stream.onerror = disconnected;
  }
  function close() {
    stream?.close();
    stream = undefined;
    clearInterval(fallback);
    fallback = undefined;
  }
  // Network changes can leave an apparently open stream without any events.
  function reconnect() {
    close();
    open();
  }
  window.addEventListener('online', reconnect);
  window.addEventListener('offline', disconnected);
  window.addEventListener('pagehide', close);
  const resume = event => { if (event.persisted) reconnect(); };
  window.addEventListener('pageshow', resume);
  open();
  return () => {
    close();
    window.removeEventListener('online', reconnect);
    window.removeEventListener('offline', disconnected);
    window.removeEventListener('pagehide', close);
    window.removeEventListener('pageshow', resume);
  };
}
