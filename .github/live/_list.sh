#!/usr/bin/env bash
# Which scripts of .github/live a run of live.yml takes, as the lines of
# $GITHUB_OUTPUT: `matrix` (JSON) and `tests` (whether any needs the tests).
#
#   _list.sh all                    every script but those that wait to be asked
#   _list.sh only "<target>[/<product>] ..."
#   _list.sh changed < paths        what the paths of a pull request concern
set -euo pipefail
cd "$(dirname "$0")/../.."

die() {
  echo "::error::$*" >&2
  exit 1
}

mode=${1:-all}
scripts=$(ls .github/live/*/*.sh | sed 's|^\.github/live/||; s|\.sh$||' | grep -v '/_')
wanted="" # one <target>[/<product>] a line
case "$mode" in
  all) ;;
  only)
    wanted=$(printf '%s' "${2:-}" | tr ', ' '\n\n' | sed '/^$/d')
    test -n "$wanted" || die "nothing was asked for"
    while read -r name; do
      # Compared as text: what a person typed is never a pattern.
      printf '%s\n' "$scripts" | awk -v n="$name" '$0 == n || index($0, n "/") == 1 { f = 1 } END { exit !f }' ||
        die "no script .github/live/$name.sh, nor a target of that name"
    done <<< "$wanted"
    ;;
  changed)
    while read -r path; do
      case "$path" in
        *.md) ;;
        .github/live/*/_*) path=${path#.github/live/} && wanted+="${path%%/*}"$'\n' ;;
        .github/live/*/*.sh) path=${path#.github/live/} && wanted+="${path%.sh}"$'\n' ;;
        crates/paapeos-providers/tests/live_*.rs)
          path=${path##*/live_} && wanted+="${path%.rs}"$'\n' ;;
        # What every script shares.
        .github/live/* | .github/workflows/live.yml | crates/paapeos-providers/tests/live/*) mode=all ;;
      esac
    done
    ;;
  *) die "unknown mode $mode" ;;
esac

rows="" tests=false
for script in $scripts; do
  target=${script%/*} product=${script#*/} file=.github/live/$script.sh
  [[ $target =~ ^[a-z0-9-]+$ && $product =~ ^[a-z0-9-]+$ ]] || die "$file: names are a-z, 0-9 and -"
  runs_on=ubuntu-latest minutes=20 rust=false cache="" proof=test asked=false
  for option in $(sed -n 's/^# live: *//p' "$file" | tr -d '\r'); do
    value=${option#*=}
    [[ $value =~ ^[A-Za-z0-9._-]+$ ]] || die "$file: $option"
    case "$option" in
      runs-on=*) runs_on=$value ;;
      minutes=*) [[ $value =~ ^[0-9]+$ ]] || die "$file: $option"; minutes=$value ;;
      rust=yes) rust=true ;;
      cache=*) cache=$value ;;
      proof=script | proof=test) proof=$value ;;
      when=asked) asked=true ;;
      *) die "$file: unknown option $option" ;;
    esac
  done
  if [ "$proof" = test ]; then
    [ -f "crates/paapeos-providers/tests/live_${target//-/_}.rs" ] ||
      die "$file: no crates/paapeos-providers/tests/live_${target//-/_}.rs; write it, or say proof=script"
    [ "$runs_on" = ubuntu-latest ] || die "$file: the tests are built for ubuntu-latest"
  fi
  # A test file's name has _ where the target has -.
  named=$(printf '%s\n' "$wanted" | awk -v s="$script" -v t="$target" -v u="${target//-/_}" '$0 == s || $0 == t || $0 == u { print "yes"; exit }')
  if [ "$named" != yes ] && { [ "$mode" != all ] || [ "$asked" = true ]; }; then continue; fi
  if [ "$proof" = test ]; then tests=true; fi
  rows+="${rows:+,}{\"target\":\"$target\",\"product\":\"$product\",\"runs_on\":\"$runs_on\",\"minutes\":$minutes,\"rust\":$rust,\"cache\":\"$cache\",\"proof\":\"$proof\"}"
done
echo "matrix=[$rows]"
echo "tests=$tests"
