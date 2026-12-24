#!/usr/bin/env bash
# Lists a finished release folder's files in its files.txt. In-app updates replace the folder only
# when it holds nothing else, so run this after everything is in place.
set -euo pipefail

cd "${1:?usage: list-files.sh <package-directory>}"
: > files.txt
files="$(find . \( -type f -o -type l \) | sed 's|^\./||' | LC_ALL=C sort)"
printf '%s\n' "$files" > files.txt
