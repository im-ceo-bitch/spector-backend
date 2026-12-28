// The browser can use an opaque origin for file:// pages. The worker and its
// RTL module therefore need self-contained URLs, without relative imports.
window.maplibreReady = (async () => {
  const moduleURL = payload => URL.createObjectURL(new Blob([
    Uint8Array.from(atob(payload), ch => ch.charCodeAt(0))
  ], {type: 'text/javascript'}));
  const main = moduleURL('__MAIN__');
  let gl;
  try {
    gl = await import(main);
  } finally {
    URL.revokeObjectURL(main);
  }
  // Keep the worker URL alive for later style changes and map recreation.
  gl.setWorkerUrl(moduleURL('__WORKER__'));
  gl.setWorkerCount(2);
  await gl.setRTLTextPlugin('data:text/javascript;base64,__RTL__#rtl.mjs', false);
  if (gl.getRTLTextPluginStatus() !== 'loaded') throw Error('RTL initialization failed');
  window.maplibregl = gl;
  return gl;
})();
