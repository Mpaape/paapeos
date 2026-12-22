#!/usr/bin/env bash
# Uptime Kuma with three monitors: one that answers, whose address holds a
# password, one that does not, and one that still has retries left. It has no
# REST API: the Socket.IO client in its own image does what its page does.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:13001
PASSWORD=$(live_secret admin-password)
MONITORED=$(live_secret monitored-password)
export PASSWORD MONITORED

docker run -d --name uptime-kuma -p 127.0.0.1:13001:3001 -e UPTIME_KUMA_DB_TYPE=sqlite \
  "$(live_image louislam/uptime-kuma 2.5.13@sha256:d4cc60d8f4f2b103425ae4206ddbb2f2cc8f01b3280c7b9f9b4f1a5dc9eb279e 2)"
live_wait "$url/" 180

# <what to do> on standard input, as a program with `ask(event, ...)`.
kuma() {
  docker exec -i -e PASSWORD -e MONITORED uptime-kuma node - <<JS
const socket = require("socket.io-client")("http://127.0.0.1:3001");
const ask = (event, ...sent) => new Promise((done, fail) =>
  socket.timeout(30000).emit(event, ...sent, (late, answer) =>
    late || !answer.ok ? fail(new Error(event + ": " + (late || answer.msg))) : done(answer)));
(async () => {
$(cat)
  process.exit(0);
})().catch((error) => { console.error(error.message); process.exit(1); });
JS
}

kuma <<'JS'
  await ask("setup", "admin", process.env.PASSWORD);
  await ask("login", { username: "admin", password: process.env.PASSWORD, token: "" });
  const add = (name, url, more) => ask("add", {
    type: "http", name, url, method: "GET", interval: 20, retryInterval: 3600, resendInterval: 0,
    maxretries: 0, maxredirects: 10, timeout: 10, accepted_statuscodes: ["200-299"], notificationIDList: {},
    kafkaProducerBrokers: [], kafkaProducerSaslOptions: { mechanism: "None" }, rabbitmqNodes: [], conditions: [],
    ...more,
  });
  await add('Web "main", {eu}', "http://ana:" + process.env.MONITORED + "@127.0.0.1:3001/");
  await add("Nobody home", "http://127.0.0.1:1/");
  await add("Not decided", "http://127.0.0.1:1/", { maxretries: 5 });
JS

# While no key was ever made, the login opens the page.
page() { curl --fail --silent --show-error -u "$1" "$url/metrics"; }
ran() { [ "$(page "admin:$PASSWORD" | grep -c '^monitor_status{')" = 3 ]; }
live_until 90 "the three monitors" ran

key=$(kuma <<'JS'
  await ask("login", { username: "admin", password: process.env.PASSWORD, token: "" });
  console.log((await ask("addAPIKey", { name: "paapeos", expires: null, active: true })).key);
JS
)
live_keep token "$key"

mkdir -p live-artifacts
page ":$key" | sed "s/$MONITORED/hunter2/g" > live-artifacts/metrics.txt

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
live_export LOGIN_FILE "$LIVE_DIR/admin-password"
live_export MONITORED "$MONITORED"
