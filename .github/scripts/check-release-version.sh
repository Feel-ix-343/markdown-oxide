#!/usr/bin/env bash
# Fail unless the release tag, Cargo.toml and Cargo.lock all agree on the
# markdown-oxide version, and Cargo.lock is up to date (`--locked` would pass).
#
# usage: check-release-version.sh [tag]
#   tag: e.g. v0.25.12. If omitted, only Cargo.toml vs Cargo.lock is checked.
set -euo pipefail

tag="${1:-}"
fail=0
err() {
  echo "::error title=Release version check::$*"
  fail=1
}

toml_version="$(
  cargo metadata --no-deps --format-version 1 \
    | jq -r '.packages[] | select(.name == "markdown-oxide") | .version'
)"
lock_version="$(
  awk '/^name = "markdown-oxide"$/ { getline; gsub(/version = |"/, ""); print; exit }' Cargo.lock
)"

echo "tag:        ${tag:-<none>}"
echo "Cargo.toml: ${toml_version}"
echo "Cargo.lock: ${lock_version:-<missing>}"

if [[ -n "$tag" ]]; then
  if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    err "tag '${tag}' is not of the form vX.Y.Z"
  elif [[ "${tag#v}" != "$toml_version" ]]; then
    err "tag ${tag} does not match Cargo.toml version ${toml_version}. Bump Cargo.toml to ${tag#v}, run 'cargo update -p markdown-oxide', commit both files, then re-tag that commit."
  fi
fi

if [[ "$lock_version" != "$toml_version" ]]; then
  err "Cargo.lock has markdown-oxide ${lock_version:-<missing>} but Cargo.toml has ${toml_version}. Run 'cargo update -p markdown-oxide' and commit Cargo.lock."
fi

if ! cargo metadata --locked --format-version 1 >/dev/null; then
  err "Cargo.lock is out of date with Cargo.toml ('--locked' fails). Run 'cargo update -p markdown-oxide' (or 'cargo build') and commit Cargo.lock."
fi

if [[ "$fail" -ne 0 ]]; then
  exit 1
fi
echo "OK: versions agree and Cargo.lock is up to date."
