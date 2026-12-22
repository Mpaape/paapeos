#!/usr/bin/env bash
# Miniflux with its PostgreSQL, two feeds served next to it, and an API key.
# One of the feeds is taken away afterwards, so it fails to refresh.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080
password=$(live_secret admin-password)
database=$(live_secret database-password)

mkdir -p "$LIVE_DIR/www"
cat > "$LIVE_DIR/www/notes.xml" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <title>Release notes</title><link>https://example.org/notes</link><description>Notes</description>
  <item><title>Second &amp; newest</title><link>https://example.org/notes/2</link><guid>notes-2</guid>
    <pubDate>Wed, 02 Dec 2026 10:00:00 GMT</pubDate><description>Two.</description></item>
  <item><title>First</title><link>https://example.org/notes/1</link><guid>notes-1</guid>
    <pubDate>Tue, 01 Dec 2026 10:00:00 GMT</pubDate><description>One.</description></item>
</channel></rss>
XML
cat > "$LIVE_DIR/www/gone.xml" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <title>Soon gone</title><link>https://example.org/gone</link><description>Gone</description>
  <item><title>Oldest</title><link>https://example.org/gone/1</link><guid>gone-1</guid>
    <pubDate>Mon, 30 Nov 2026 10:00:00 GMT</pubDate><description>Zero.</description></item>
</channel></rss>
XML
chmod -R a+rX "$LIVE_DIR/www"

docker network create live
docker run -d --name feeds --network live -v "$LIVE_DIR/www:/www:ro" \
  busybox:1.37@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028 \
  httpd -f -p 80 -h /www
docker run -d --name database --network live \
  -e POSTGRES_USER=miniflux -e POSTGRES_DB=miniflux -e POSTGRES_PASSWORD="$database" \
  postgres:18-alpine@sha256:8b91ad9fee480dd9c050dd82285299bd6922db2a7cf19afb00fdb936ec561ce5
# Over TCP: the server that prepares the database listens on its socket only.
live_until 60 PostgreSQL docker exec database pg_isready -h 127.0.0.1 -U miniflux
docker run -d --name miniflux --network live -p 127.0.0.1:18080:8080 \
  -e DATABASE_URL="postgres://miniflux:$database@database/miniflux?sslmode=disable" \
  -e RUN_MIGRATIONS=1 -e CREATE_ADMIN=1 -e ADMIN_USERNAME=admin -e ADMIN_PASSWORD="$password" \
  -e FETCHER_ALLOW_PRIVATE_NETWORKS=1 \
  "$(live_image miniflux/miniflux 2.3.6@sha256:80e9be0525e4aa9f73af94eeead7aa95bbbde719539ca0622ff9c344c6c7e4bf)"
live_wait "$url/healthcheck"

api() { # <method> <path> [body]
  curl --fail-with-body --silent --show-error -u "admin:$password" -X "$1" "$url$2" \
    -H 'Content-Type: application/json' ${3:+--data "$3"}
}
key=$(api POST /v1/api-keys '{"description":"paapeos"}' | jq -r .token)
live_keep token "$key"

api POST /v1/feeds '{"feed_url":"http://feeds/notes.xml"}'
gone=$(api POST /v1/feeds '{"feed_url":"http://feeds/gone.xml"}' | jq -r .feed_id)
rm "$LIVE_DIR/www/gone.xml"
# Miniflux answers the refresh of a feed that is not there with an error.
if api PUT "/v1/feeds/$gone/refresh"; then echo "the refresh was accepted"; fi

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
