// Start the Rust WebAssembly application. The local Tizen and Android
// packages may read a file; the same page on the server runs at that
// server's origin and can use the device flow without cross-origin access.
(function () {
  var server = document.querySelector('meta[name="paapeos-server"]');
  if (server && !server.content && location.pathname === '/tv/' &&
      (location.protocol === 'http:' || location.protocol === 'https:')) {
    server.content = location.origin;
  }
  // The application holds every other sentence. This one is for when it is
  // not there: what went wrong is for who develops it.
  function failed(why) {
    var language = (navigator.language || '').slice(0, 2);
    var words = {
      pt: 'O paapeOS não abriu nesta TV. Feche e abra de novo; se continuar assim, avise quem cuida da casa.',
      es: 'paapeOS no se abrió en esta TV. Ciérralo y ábrelo de nuevo; si sigue así, avisa a quien cuida la casa.'
    }[language] || 'paapeOS did not open on this television. Close it and open it again; if it stays like this, tell whoever looks after the house.';
    var start = document.querySelector('meta[name="paapeos-start"]');
    if ((start && start.content === 'diagnosis') || /[?&]start=diagnosis/.test(location.search)) {
      words += ' (' + why + ')';
    }
    console.error(why);
    document.getElementById('boot').textContent = words;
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
