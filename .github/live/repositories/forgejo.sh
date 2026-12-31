#!/usr/bin/env bash
# Forgejo with the four kinds of package of one organization: an image of two
# platforms, a Debian and an RPM package and one of NuGet, each made here.
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_things.sh"

host=127.0.0.1:13000 url=http://127.0.0.1:13000
password=$(live_secret admin-password)
docker run -d --name forgejo -p "$host:3000" \
  -e FORGEJO__security__INSTALL_LOCK=true \
  -e FORGEJO__server__ROOT_URL="$url/" \
  "$(live_image codeberg.org/forgejo/forgejo 15.0.5@sha256:eda2e378442d2f18cfa563994f8ad66e71f04ac9c3bb4259cc57bdd641890f5c 15)"
live_wait "$url/api/healthz"
admin() { docker exec -u git forgejo forgejo admin user "$@"; }
admin create --admin --username ana --email ana@example.org --password "$password" --must-change-password=false
token=$(admin generate-access-token --username ana --token-name setup --scopes all --raw)
live_keep setup-token "$token"

call() { # <method> <path> [JSON]
  curl --fail-with-body --silent --show-error -X "$1" "$url/api/v1$2" -H "Authorization: token $token" \
    ${3:+-H 'Content-Type: application/json' --data "$3"}
}
# In capitals: an image has its owner in lower case.
call POST /orgs '{"username":"Lab","visibility":"private"}'

things_builder
docker login "$host" --username ana --password-stdin <<< "$token"
things_image "$host/lab/team/site:1.0.0" "first"

put() { curl --fail-with-body --silent --show-error --user "ana:$token" --upload-file "$1" "$url/api/packages/Lab/$2"; }

deb=$LIVE_DIR/deb
mkdir -p "$deb/DEBIAN" "$deb/usr/share/tool"
echo "a tool" > "$deb/usr/share/tool/README"
for architecture in amd64 arm64; do
  printf 'Package: tool\nVersion: 1:2.0-1\nArchitecture: %s\nMaintainer: Ana <ana@example.org>\nDescription: a tool\n' \
    "$architecture" > "$deb/DEBIAN/control"
  dpkg-deb --root-owner-group --build "$deb" "$LIVE_DIR/$architecture.deb"
  put "$LIVE_DIR/$architecture.deb" debian/pool/stable/main/upload
done

sudo apt-get install -y -qq rpm > /dev/null
cat > "$LIVE_DIR/tool.spec" <<'SPEC'
Name: tool
Version: 2.0
Release: 1
Summary: a tool
License: MIT
BuildArch: noarch
%description
a tool
%files
SPEC
rpmbuild --quiet -bb --define "_topdir $LIVE_DIR/rpm" "$LIVE_DIR/tool.spec"
put "$LIVE_DIR/rpm/RPMS/noarch/tool-2.0-1.noarch.rpm" rpm/upload

nupkg=$LIVE_DIR/nupkg
mkdir -p "$nupkg/tools"
echo "Write-Output 'a tool'" > "$nupkg/tools/chocolateyInstall.ps1"
for version in 2.0.0 2.1.0-beta.1; do
  cat > "$nupkg/tool.nuspec" <<XML
<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2013/05/nuspec.xsd">
  <metadata><id>Tool.Lab</id><version>$version</version><authors>Ana</authors><description>a tool</description></metadata>
</package>
XML
  rm -f "$LIVE_DIR/tool.nupkg"
  (cd "$nupkg" && zip -qr "$LIVE_DIR/tool.nupkg" .)
  curl --fail-with-body --silent --show-error -X PUT --user "ana:$token" -F "package=@$LIVE_DIR/tool.nupkg" "$url/api/packages/Lab/nuget/"
done

# What the server is given may read packages and nothing more.
live_keep token "$(admin generate-access-token --username ana --token-name paapeos --scopes read:package,read:repository --raw)"

mkdir -p live-artifacts
for type in container debian rpm nuget; do
  call GET "/packages/Lab?type=$type&limit=50&page=1" | jq . > "live-artifacts/list-$type.json"
done
call GET /packages/Lab/debian/tool/1:2.0-1/files | jq . > live-artifacts/files-debian.json
call GET /packages/Lab/rpm/tool/2.0-1/files | jq . > live-artifacts/files-rpm.json
call GET /packages/Lab/nuget/Tool.Lab/2.0.0/files | jq . > live-artifacts/files-nuget.json
feed="$url/api/packages/Lab/nuget"
raw() { curl --fail-with-body --silent --show-error --user "ana:$token" "$@"; }
raw "$feed/index.json" | jq . > live-artifacts/v3-index.json
raw "$feed/query?q=&skip=0&take=100&prerelease=true&semVerLevel=2.0.0" | jq . > live-artifacts/v3-search.json
raw "$feed/package/tool.lab/index.json" | jq . > live-artifacts/v3-versions.json
raw --get "$feed/Packages()" --data-urlencode '$skip=0' --data-urlencode '$top=100' > live-artifacts/v2-packages.xml || true
raw --get "$feed/FindPackagesById()" --data-urlencode "id='Tool.Lab'" > live-artifacts/v2-by-id.xml || true
raw "$feed/Packages(Id='Tool.Lab',Version='2.0.0')" > live-artifacts/v2-entry.xml || true

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
