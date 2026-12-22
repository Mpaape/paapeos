#!/usr/bin/env bash
# Home Assistant with its `demo` integration and a scene, an owner made
# through onboarding, two devices put in an area, and a second person who is
# not an administrator.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18123
client=$url/
owner_password=$(live_secret owner-password)
reader_password=$(live_secret reader-password)

mkdir -p "$LIVE_DIR/config"
cat > "$LIVE_DIR/config/configuration.yaml" <<'YAML'
homeassistant:
  name: Live home
  unit_system: metric
  time_zone: UTC
api:
config:
onboarding:
demo:
scene:
  - name: Movie night
    entities:
      light.kitchen_lights: "off"
YAML
docker run -d --name home-assistant -p 127.0.0.1:18123:8123 -v "$LIVE_DIR/config:/config" \
  "$(live_image homeassistant/home-assistant 2026.12.3@sha256:fa89e5dd48140095bf5294949a4c8fdf5fd1bcf25bd2ef5b94638a68a140bbae stable)"
live_wait "$url/api/onboarding" 180

post() { # <path> <JSON>
  curl --fail-with-body --silent --show-error "$url$1" -H 'Content-Type: application/json' --data "$2"
}
token() { # <authorization code>
  curl --fail-with-body --silent --show-error "$url/auth/token" \
    --data-urlencode grant_type=authorization_code \
    --data-urlencode "client_id=$client" --data-urlencode "code=$1" | jq -r .access_token
}
code=$(post /api/onboarding/users "$(jq -n --arg password "$owner_password" --arg client "$client" \
  '{name: "Owner", username: "owner", password: $password, client_id: $client, language: "en"}')" | jq -r .auth_code)
live_keep token "$(token "$code")"

# The demo's devices appear after the server answers.
states() {
  curl --fail --silent "$url/api/states" -H "Authorization: Bearer $(cat "$LIVE_DIR/token")"
}
demo_ready() {
  states | jq -e '[.[].entity_id] | contains(["light.ceiling_lights", "climate.hvac", "scene.movie_night"])
    and any(.[]; startswith("sensor.outside_temperature_battery"))'
}
live_until 120 "the demo devices" demo_ready

# Areas and people are only changed over the WebSocket: the image has a client.
docker exec -i -e TOKEN="$(cat "$LIVE_DIR/token")" -e PASSWORD="$reader_password" home-assistant python3 - <<'PY'
import asyncio, os
import aiohttp

async def main():
    async with aiohttp.ClientSession() as session:
        async with session.ws_connect("http://127.0.0.1:8123/api/websocket", max_msg_size=0) as ws:
            await ws.receive_json()
            await ws.send_json({"type": "auth", "access_token": os.environ["TOKEN"]})
            assert (await ws.receive_json())["type"] == "auth_ok"
            count = 0

            async def call(type, **data):
                nonlocal count
                count += 1
                await ws.send_json({"id": count, "type": type, **data})
                answer = await ws.receive_json()
                assert answer["success"], (type, answer["error"])
                return answer["result"]

            areas = {a["name"]: a["area_id"] for a in await call("config/area_registry/list")}
            devices = await call("config/device_registry/list")
            for name, area in (("Ceiling Lights", "Living Room"), ("Outside Temperature", "Kitchen")):
                device = next(d["id"] for d in devices if d["name"] == name)
                await call("config/device_registry/update", device_id=device, area_id=areas[area])
            user = await call("config/auth/create", name="Reader", group_ids=["system-users"])
            await call("config/auth_provider/homeassistant/create", user_id=user["user"]["id"],
                       username="reader", password=os.environ["PASSWORD"])

asyncio.run(main())
PY

flow=$(post /auth/login_flow "$(jq -n --arg client "$client" \
  '{client_id: $client, handler: ["homeassistant", null], redirect_uri: $client}')" | jq -r .flow_id)
code=$(post "/auth/login_flow/$flow" "$(jq -n --arg password "$reader_password" --arg client "$client" \
  '{username: "reader", password: $password, client_id: $client}')" | jq -r .result)
live_keep reader-token "$(token "$code")"

# What the server really says, to renew the fixtures from.
mkdir -p live-artifacts
states | jq . > live-artifacts/states.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
live_export READER_TOKEN_FILE "$LIVE_DIR/reader-token"
