// Appended to the worker's wasm-bindgen glue when the WGT is made.
// Tizen exposes the socket manager and synchronous DNS to workers only.
function connectServer(name, port) {
  const t = self.tizentvwasm, m = t.SocketsManager;
  const addresses = new t.HostResolverSync().getHostByName(name).getAddrList();
  for (const a of addresses) {
    const fd = m.create(a.family, 'sock_stream', 0);
    try {
      const timeout = new t.SockOptTimeVal(10, 0);
      m.setSockOpt(fd, 'sol_socket', 'so_sndtimeo', timeout);
      m.setSockOpt(fd, 'sol_socket', 'so_rcvtimeo', timeout);
      m.connect(fd, new t.NetAddress(a.family, a.bytes, port));
      return fd;
    } catch (_) {
      m.close(fd);
    }
  }
  throw Error('No address answered');
}

self.onmessage = ({data}) => {
  try {
    const xhr = new XMLHttpRequest();
    xhr.open('GET', 'paapeos_tv_tls_bg.wasm', false);
    xhr.responseType = 'arraybuffer';
    xhr.send();
    wasm_bindgen.initSync({module: xhr.response});
    postMessage(wasm_bindgen.exchange(JSON.stringify(serverSettings), data));
  } catch (e) {
    postMessage(JSON.stringify([0, String(e)]));
  }
};

