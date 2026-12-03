#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The decisions behind the daily release (.github/workflows/daily-release.yml),
# kept here so they can be tried locally.
#
#   build-support/daily-release.sh plan     print go/version/next/reason
#   build-support/daily-release.sh prepare  make the tree ready to tag
#   build-support/daily-release.sh bump     set the next development version
#
# Versions are the release date, YYYY.M.D in New York time (2026.12.3 is
# December 3rd), so each daily release has a new one, and the year and
# month follow the calendar.
# plan: release if main has commits since the last v* tag, as today's
# date. `next` is tomorrow's date, which main moves to for dev builds.
# prepare: set the version to today's date (Cargo.toml, Cargo.lock, the
# notes file written so far), take the "(in progress)" mark off the notes,
# or write notes from the commit list when there are none.
#
# HEMATITE_TODAY=YYYY-MM-DD overrides today's date, for tests.
set -eu

day=${HEMATITE_TODAY:-$(TZ=America/New_York date +%F)}
version=$(date -d "$day" +%Y.%-m.%-d)
next=$(date -d "$day + 1 day" +%Y.%-m.%-d)
current=$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)
prev=$(git describe --tags --abbrev=0 --match 'v[0-9]*' HEAD 2>/dev/null || true)

plan() {
  # The workflow's own "Start X development" bump doesn't count as news.
  if [ -n "$prev" ] && [ -z "$(git log --format=%s "$prev..HEAD" | grep -v '^Start .* development$' | head -1)" ]; then
    echo "go=false"
    echo "reason=nothing new since $prev"
  elif git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
    echo "go=false"
    echo "reason=v$version already exists: already released today"
  else
    echo "go=true"
    echo "reason=releasing $version (${prev:-first release})"
  fi
  echo "version=$version"
  echo "next=$next"
  echo "prev=$prev"
}

set_version() {
  sed -i "0,/^version = \".*\"/s//version = \"$1\"/" Cargo.toml
  sed -i "/^name = \"hematite[a-z-]*\"$/{n;s/^version = \".*\"$/version = \"$1\"/}" Cargo.lock
}

prepare() {
  notes="docs/releases/$version.md"
  if [ "$version" != "$current" ]; then
    # Carry any notes forward from the previously planned release date.
    set_version "$version"
    if [ -f "docs/releases/$current.md" ] && [ ! -f "$notes" ]; then
      git mv "docs/releases/$current.md" "$notes"
      sed -i "s/$current/$version/g" "$notes"
    fi
  fi
  if [ -f "$notes" ]; then
    sed -i '1s/ (in progress)\././; 1s/ (in progress)//' "$notes"
  else
    {
      echo "Hematite **$version**: the changes since ${prev#v}."
      echo
      echo "## Changes"
      echo
      git log --no-merges --format='- %s' ${prev:+"$prev..HEAD"} |
        grep -v -e '^- Start .* development$' -e '^- Release [0-9.]*$' || true
    } > "$notes"
    git add "$notes"
  fi
  echo "$version"
}

case "${1:-}" in
  plan) plan ;;
  prepare) prepare ;;
  bump) set_version "$next" ;;
  *) echo "usage: daily-release.sh plan|prepare|bump" >&2; exit 2 ;;
esac
