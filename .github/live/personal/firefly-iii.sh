#!/usr/bin/env bash
# Firefly III on SQLite, its first user with a Personal Access Token, and
# accounts in two currencies: more than one page of them, one with a payment.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080
app_key=$(live_secret app-key)
app_key=${app_key:0:32} # exactly this long
live_mask "$app_key"

docker run -d --name firefly-iii -p 127.0.0.1:18080:8080 \
  -e APP_KEY="$app_key" -e APP_URL="$url" -e SITE_OWNER=owner@example.org \
  -e DB_CONNECTION=sqlite -e TZ=UTC \
  "$(live_image fireflyiii/core version-6.7.23@sha256:7dcdf25e2cbed5370c4e42ddd641835f04e30fd11818befc88a3831b08214613)"
live_wait "$url/health" 300

# Its own command, which works only when the environment says testing, and the
# image has cached its configuration. It prints the password, which nothing
# here needs.
docker exec -e APP_ENV=testing -e APP_CONFIG_CACHE=/tmp/no-config.php firefly-iii php artisan system:create-first-user owner@example.org \
  > "$LIVE_DIR/first-user" || live_die "no first user: $(cat "$LIVE_DIR/first-user")"
# What the page Options, Profile, OAuth does; the image has no tinker.
token=$(docker exec -i firefly-iii php <<'PHP'
<?php
require 'vendor/autoload.php';
$app = require 'bootstrap/app.php';
$app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();
app(Laravel\Passport\ClientRepository::class)->createPersonalAccessGrantClient('live', null);
echo FireflyIII\User::firstOrFail()->createToken('paapeos')->accessToken;
PHP
)
token=$(grep -oE 'eyJ[A-Za-z0-9_.-]+' <<< "$token") || live_die "no token"
live_keep token "$token"

api() { # <path> [body]
  curl --fail-with-body --silent --show-error "$url/api/v1/$1" -H "Authorization: Bearer $token" \
    -H 'Accept: application/vnd.api+json' -H 'Content-Type: application/json' ${2:+--data "$2"}
}
account() { # <name> <role> <currency> <opening balance> [more fields]
  api accounts "{\"type\":\"asset\",\"name\":\"$1\",\"account_role\":\"$2\",\"currency_code\":\"$3\",
    \"opening_balance\":\"$4\",\"opening_balance_date\":\"2026-11-01\"${5:+,$5}}" > /dev/null
}
account Everyday defaultAsset EUR 1234.56
account "Kept apart" savingAsset EUR 5000 '"include_net_worth":false'
account Wallet cashWalletAsset EUR 0.10
account Card ccAsset USD -3.50 '"credit_card_type":"monthlyFull","monthly_payment_date":"2026-11-15"'
account Closed defaultAsset EUR 9.99 '"active":false'
# The adapter asks for 100 accounts at a time.
for number in $(seq 100); do
  account "Jar $number" sharedAsset EUR 1 '"include_net_worth":false'
done
api transactions '{"transactions":[{"type":"withdrawal","date":"2026-11-02","amount":"1.11",
  "description":"Bread","source_name":"Everyday","destination_name":"Bakery"}]}' > /dev/null

mkdir -p live-artifacts
api 'accounts?type=asset&limit=5&page=1' > live-artifacts/accounts.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
