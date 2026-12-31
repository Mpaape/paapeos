#!/usr/bin/env bash
# The scripts of .github/live a run of live.yml takes, as the line
# `matrix=<JSON>` of $GITHUB_OUTPUT.
#
#   list.sh all              but those that say `when: by hand`
#   list.sh only "<target>[/<product>] ..."
#   list.sh changed < paths     those whose script or test file is in the paths,
#                               without macOS: no pull request waits for one,
#                               it runs on the schedule and by name, and without
#                               those that say `when: by hand`
set -euo pipefail
cd "$(dirname "$0")/../../.."

die() {
  echo "::error::$*" >&2
  exit 1
}

mode=${1:?all, only or changed}
wanted=""
case "$mode" in
  all) ;;
  only) wanted=$(printf '%s' "${2:-}" | tr -s ', ' '\n') && [ -n "$wanted" ] || die "nothing was asked for" ;;
  changed) wanted=$(cat) ;;
  *) die "unknown mode $mode" ;;
esac
# Whole lines, as text: what a person typed is never a pattern.
# Not through a pipe: grep leaves at the first match, and the rest of a long
# list would then fail the pipe and read as "not named".
named() { grep -qxF -e "$1" <<< "$wanted"; }
header() { sed -n "s/^# $1: *//p" "$file" | head -n1 | tr -d '\r'; }

rows="" known=""
for file in .github/live/*/*.sh; do
  script=${file#.github/live/} && script=${script%.sh}
  target=${script%/*} product=${script#*/}
  # A name that starts with _ is a shared helper.
  if [[ $target == _* || $product == _* ]]; then continue; fi
  [[ $script =~ ^[a-z0-9-]+/[a-z0-9-]+$ ]] || die "$file: names are a-z, 0-9 and -"
  known+="$script"$'\n'"$target"$'\n'

  runs_on=$(header runs-on) cache=$(header cache) test=$(header test)
  runs_on=${runs_on:-ubuntu-latest}
  test=${test:-paapeos-providers live_${target//-/_} ${product//-/_}}
  [[ $runs_on =~ ^[a-z0-9.-]+$ && $cache =~ ^[a-z0-9-]*$ ]] || die "$file: runs-on or cache"
  package="" suite="" filter="" source=""
  if [ "$test" != none ]; then
    [[ $test =~ ^[a-z0-9-]+\ [a-z0-9_]+\ [a-z0-9_:]+$ ]] || die "$file: test is <package> <test target> <filter>, or none"
    read -r package suite filter <<< "$test"
    source=crates/$package/tests/$suite.rs
    [ -f "$source" ] || die "$file: there is no $source"
  fi

  # One that takes long is run by its name alone.
  if [ "$mode" != only ] && [ "$(header when)" = "by hand" ]; then continue; fi
  case "$mode" in
    only) named "$script" || named "$target" || continue ;;
    changed)
      [[ $runs_on != macos-* ]] || continue
      named "$file" || { [ -n "$source" ] && named "$source"; } || continue ;;
  esac
  rows+="${rows:+,}{\"target\":\"$target\",\"product\":\"$product\",\"runs_on\":\"$runs_on\",\"cache\":\"$cache\",\"package\":\"$package\",\"suite\":\"$suite\",\"filter\":\"$filter\"}"
done

if [ "$mode" = only ]; then
  while read -r name; do
    grep -qxF -e "$name" <<< "$known" || die "there is no .github/live/$name.sh, nor a target of that name"
  done <<< "$wanted"
fi
echo "matrix=[$rows]"
