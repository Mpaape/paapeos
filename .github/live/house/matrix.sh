#!/usr/bin/env bash
# Synapse on SQLite with two people, Ana and Bo, and three rooms: a plain one
# with unread messages, an encrypted one without a name, and one renamed and
# then encrypted after its last message.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18008
image=$(live_image matrixdotorg/synapse v1.167.1@sha256:7349ce7195d8154b9aa1ba683cbae695d94b8eae172819bd3b372b94f2eb0550)

docker run --rm -v synapse:/data -e SYNAPSE_SERVER_NAME=example.org -e SYNAPSE_REPORT_STATS=no "$image" generate
docker run -d --name synapse -v synapse:/data -p 127.0.0.1:18008:8008 "$image"
live_wait "$url/health"

api() { # <person> <method> <path> [body]
  curl --fail-with-body --silent --show-error -X "$2" "$url/_matrix/client/v3$3" \
    -H "Authorization: Bearer $(cat "$LIVE_DIR/$1-token")" \
    -H 'Content-Type: application/json' ${4:+--data "$4"}
}
for person in ana bo; do
  password=$(live_secret "$person-password")
  docker exec synapse register_new_matrix_user -c /data/homeserver.yaml --no-admin \
    -u "$person" -p "$password" http://localhost:8008
  live_keep "$person-token" "$(curl --fail-with-body --silent --show-error "$url/_matrix/client/v3/login" \
    -H 'Content-Type: application/json' --data "$(jq -n --arg user "$person" --arg password "$password" \
      '{type: "m.login.password", identifier: {type: "m.id.user", user: $user}, password: $password}')" |
    jq -r .access_token)"
done

room() { # <body>: a room Bo makes and Ana joins
  local id
  id=$(api bo POST /createRoom "$1" | jq -r .room_id)
  api ana POST "/rooms/$id/join" '{}' > /dev/null
  echo "$id"
}
said=0
say() { # <room> <type> <content>
  said=$((said + 1))
  api bo PUT "/rooms/$1/send/$2/live-$said" "$3" > /dev/null
}

renamed=$(room '{"preset": "private_chat", "name": "Old name", "invite": ["@ana:example.org"]}')
say "$renamed" m.room.message '{"msgtype": "m.text", "body": "Before the change"}'
api bo PUT "/rooms/$renamed/state/m.room.name" '{"name": "New name"}'
api bo PUT "/rooms/$renamed/state/m.room.encryption" '{"algorithm": "m.megolm.v1.aes-sha2"}'

encrypted=$(room '{"preset": "trusted_private_chat", "is_direct": true, "invite": ["@ana:example.org"],
  "initial_state": [{"type": "m.room.encryption", "state_key": "", "content": {"algorithm": "m.megolm.v1.aes-sha2"}}]}')
# As a client writes it; the server does not look inside.
say "$encrypted" m.room.encrypted \
  '{"algorithm": "m.megolm.v1.aes-sha2", "ciphertext": "AwgAEpAB", "session_id": "live", "device_id": "LIVE", "sender_key": "live"}'

plain=$(room '{"preset": "private_chat", "name": "Family", "invite": ["@ana:example.org"]}')
say "$plain" m.room.message '{"msgtype": "m.image", "body": "photo.jpg", "url": "mxc://example.org/photo"}'
say "$plain" m.room.message '{"msgtype": "m.text", "body": "Ana, dinner at 8?", "m.mentions": {"user_ids": ["@ana:example.org"]}}'

# What the server really says, to renew the fixtures from.
mkdir -p live-artifacts
filter='{"room":{"timeline":{"limit":1,"types":["m.room.message","m.room.encrypted"]},"state":{"types":["m.room.name","m.room.canonical_alias","m.room.encryption"],"lazy_load_members":true},"ephemeral":{"not_types":["*"]}},"presence":{"not_types":["*"]}}'
for after in false true; do
  api ana GET "/sync?timeout=0&use_state_after=$after&filter=$(jq -rn --arg filter "$filter" '$filter | @uri')" |
    jq . > "live-artifacts/sync-$after.json"
done
api ana GET "/rooms/$encrypted/joined_members" | jq . > live-artifacts/joined-members.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/ana-token"
live_export BO_TOKEN_FILE "$LIVE_DIR/bo-token"
live_export PLAIN "$plain"
live_export ENCRYPTED "$encrypted"
live_export RENAMED "$renamed"
