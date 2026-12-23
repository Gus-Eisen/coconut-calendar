#!/usr/bin/env bash
# Compare the authoritative bootstrap pins to their corresponding remote branch heads.
# Report differences for review; never fetch, switch, or update any dependency checkout.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
pins=$(sed -n "/^pins='$/,/^'$/p" "$repo/scripts/bootstrap-siblings.sh" | sed '1d;$d')
[ -n "$pins" ] || { echo 'Could not read bootstrap pins' >&2; exit 1; }
failed=0
while read -r name url branch sha extra; do
    [ -n "$name" ] || continue
    if [[ ! "$name" =~ ^[a-zA-Z0-9_-]+$ || ! "$url" =~ ^https://github\.com/[a-zA-Z0-9_-]+/[a-zA-Z0-9_-]+\.git$ || ! "$sha" =~ ^[0-9a-f]{40}$ || -n "$extra" ]] || ! git check-ref-format "refs/heads/$branch"; then
        echo 'Malformed bootstrap pin' >&2
        exit 1
    fi
    if ! head=$(git ls-remote --exit-code "$url" "refs/heads/$branch"); then
        echo "$name: unable to check $branch" >&2
        failed=1
    elif [ "${head%%$'\t'*}" != "$sha" ]; then
        printf '%s: branch head differs from reviewed pin (%s -> %s); review before updating\n' \
            "$name" "$sha" "${head%%$'\t'*}"
    else
        printf '%s: reviewed pin matches %s\n' "$name" "$branch"
    fi
done <<< "$pins"
exit "$failed"
