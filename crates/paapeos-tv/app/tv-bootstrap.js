// Start the Rust WebAssembly application. The local Tizen and Android
// packages may read a file; the same page on the server runs at that
// server's origin and can use the device flow without cross-origin access.
(function () {
  var server = document.querySelector('meta[name="paapeos-server"]');
  if (server && !server.content && location.pathname === '/tv/' &&
      (location.protocol === 'http:' || location.protocol === 'https:')) {
    server.content = location.origin;
  }
  function failed(why) {
    document.getElementById('boot').textContent = 'The module did not start: ' + why;
  }
  function start(module) {
    wasm_bindgen({ module_or_path: module }).catch(failed);
  }
  var request = new XMLHttpRequest();
  request.open('GET', 'paapeos_tv_bg.wasm');
  request.responseType = 'arraybuffer';
  request.onload = function () { start(request.response); };
  request.onerror = function () { start('paapeos_tv_bg.wasm'); };
  request.send();
})();
