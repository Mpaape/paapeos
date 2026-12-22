// Appended to the worker's wasm-bindgen glue when the WGT is made.
// Tizen exposes the socket manager and synchronous DNS to workers only.
// The name is asked once for each worker. It is the browser that answers it,
// and while the television's player moves in a film it holds the browser until
// the new part comes: asked then, the answer came after 30 seconds, when the
// player had given up.
let serverAddresses;
function connectServer(name, port) {
  const t = self.tizentvwasm, m = t.SocketsManager;
  serverAddresses ||= new t.HostResolverSync().getHostByName(name).getAddrList();
  for (const a of serverAddresses) {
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
  serverAddresses = undefined;
  throw Error('No address answered');
}

function listenLocal() {
  const t = self.tizentvwasm, m = t.SocketsManager;
  const fd = m.create('af_inet', 'sock_stream', 0);
  try {
    m.bind(fd, new t.NetAddress('af_inet', new Uint8Array([127,0,0,1]), 0));
    m.listen(fd, 4);
    postMessage(JSON.stringify([m.getSockName(fd).port, 'ready']));
    return fd;
  } catch (error) {
    m.close(fd);
    throw error;
  }
}

function localPort(fd) {
  return self.tizentvwasm.SocketsManager.getSockName(fd).port;
}

function acceptLocal(server) {
  const t = self.tizentvwasm, m = t.SocketsManager;
  if (!m.poll([new t.PollFd(server, t.PollFlags.POLLIN)], 500)) return -1;
  const fd = m.accept4(server, 0);
  try {
    m.setSockOpt(fd, 'sol_socket', 'so_rcvtimeo', new t.SockOptTimeVal(2, 0));
    // Short: a write starts only when the player takes more (takesMore), and
    // then gives back what it took.
    m.setSockOpt(fd, 'sol_socket', 'so_sndtimeo', new t.SockOptTimeVal(0, 200000));
    return fd;
  } catch (error) {
    m.close(fd);
    throw error;
  }
}

// Whether the player asked for another part of the film meanwhile.
function anotherWaits(server) {
  const t = self.tizentvwasm;
  return !!t.SocketsManager.poll([new t.PollFd(server, t.PollFlags.POLLIN)], 0);
}

// Whether the player takes more of this part, waiting so many milliseconds.
function takesMore(client, ms) {
  const t = self.tizentvwasm;
  return !!t.SocketsManager.poll([new t.PollFd(client, t.PollFlags.POLLOUT)], ms);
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

