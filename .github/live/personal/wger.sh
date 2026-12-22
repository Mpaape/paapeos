#!/usr/bin/env bash
# wger on SQLite, the API key of the administrator it makes at its first
# start, and one weighing and one workout more than the adapter asks for.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080
docker run -d --name wger -p 127.0.0.1:18080:8000 \
  -e DJANGO_DB_ENGINE=django.db.backends.sqlite3 -e DJANGO_DB_DATABASE=/home/wger/db/database.sqlite \
  -e SECRET_KEY="$(live_secret secret-key)" -e SITE_URL="$url" -e TIME_ZONE=UTC \
  -e WGER_USE_GUNICORN=True -e DJANGO_COLLECTSTATIC_ON_STARTUP=False \
  "$(live_image wger/server 2.7@sha256:1c5789b93bfe5eed0b7287255782d9177027b255de2b22b59f511a693a48db04)"
live_wait "$url/api/v2/version/" 600

# It answers "Generated token <key> for user admin".
key=$(docker exec wger python3 manage.py drf_create_token admin | grep -oE '\b[0-9a-f]{40}\b')
live_keep token "$key"

api() { # <path> [body]
  curl --fail-with-body --silent --show-error "$url/api/v2/$1" -H "Authorization: Token $key" \
    -H 'Accept: application/json' -H 'Content-Type: application/json' ${2:+--data "$2"}
}
# 31 weighings and 21 workouts. The newest goes in first, so the order they
# come back in is the one that was asked for.
for day in $(seq -w 31 -1 1); do
  api weightentry/ "{\"date\":\"2026-10-$day\",\"weight\":\"80.$day\"}" > /dev/null
done
for day in $(seq -w 21 -1 1); do
  case "$day" in 21) impression=3 ;; 20) impression=1 ;; *) impression=2 ;; esac
  api workoutsession/ "{\"datetime_start\":\"2026-11-${day}T10:00:00Z\",\"datetime_end\":\"2026-11-${day}T11:00:00Z\",
    \"impression\":\"$impression\",\"notes\":\"Knee felt a bit sore\"}" > /dev/null
done

mkdir -p live-artifacts
api userprofile/ > live-artifacts/userprofile.json
api 'weightentry/?ordering=-date&limit=3' > live-artifacts/weightentry.json
api 'workoutsession/?ordering=-datetime_start&limit=3' > live-artifacts/workoutsession.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
