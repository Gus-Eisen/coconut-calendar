#!/usr/bin/env bash
# Puts the pinned RAMP stack checkouts next to this repo, where Cargo.toml's path dependencies
# and the siblings' own relative paths expect them, applies scripts/patches, then resolves the
# graph against Cargo.lock. A missing sibling is cloned; an existing one is only verified, and
# the script stops if its HEAD or tracked files differ from the pin plus its patch.
#
#   bash scripts/bootstrap-siblings.sh               set up or verify every sibling
#   bash scripts/bootstrap-siblings.sh record-winit  write the winit patch from an existing ../winit
#
# Needs git, curl, tar, patch, diff, cargo, and sha256sum or shasum.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
parent=$(dirname "$repo")
patches=$repo/scripts/patches
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Directory, clone URL, branch the pin was taken from, pinned commit.
pins='
air_live    https://github.com/EllaCouch20/air_live.git   master          1952ab9bf52c4d5809b14a87d3193929100161c4
air_server  https://github.com/ramp-stack/air_server.git  stack-refactor  19672f607c3788d868947fb929edba1d199f65a1
chk         https://github.com/ramp-stack/chk.git         master          5b3eaca45ec5f5056fc0e306d36e57981f703100
maverick_os https://github.com/ramp-stack/maverick_os.git stack-refactor  f407450dbeba6072f34306e5e7e862df60313df4
moderation  https://github.com/ramp-stack/moderation.git  master          a5c037703d42ad6f26d865854a20ab8447c235ce
pelican-chk https://github.com/ramp-stack/pelican-chk.git master          286d166b13e320624ad9f6b52c860976acde5523
pelican_ui  https://github.com/ramp-stack/pelican_ui.git  master          6212e3f6e6dc886d01e0fa1eda3ba7681708f315
prism       https://github.com/ramp-stack/prism.git       stack-refactor  1b328f22377f94da096abb3bdbc088745b67e155
ptsd        https://github.com/ramp-stack/ptsd.git        master          f43c34c84b35b61dd083e229bb07775eb1dd2c6e
ramp        https://github.com/ramp-stack/ramp.git        stack-refactor  01c194a64b3c025e40888dca0dd96b6247528439
wgpu_prism  https://github.com/ramp-stack/wgpu_prism.git  stack-refactor  58cb847d063b35d3ad5591dd94f5a9e2bea65bd1
'
# ../winit is the published ramp-winit 0.30.15 plus the iOS workaround in its patch.
winit_url=https://static.crates.io/crates/ramp-winit/ramp-winit-0.30.15.crate
winit_sha256=c6b3b191f1e8adc40ecef2ff2325afb06c4a71388e8c719daf311de86c5bd11e
winit_patch=$patches/ramp-winit-0.30.15.diff

fail() {
    echo "bootstrap-siblings: $*" >&2
    exit 1
}

# Clones a missing sibling at its pin and applies its patch; checks an existing one.
sibling() {
    local name=$1 url=$2 sha=$3 dir=$parent/$1 patch=$patches/$1.diff
    if [ ! -e "$dir" ]; then
        local checkout=$tmp/clone-$name
        git init --quiet "$checkout"
        git -C "$checkout" remote add origin "$url"
        git -C "$checkout" fetch --quiet --depth=1 origin "$sha"
        git -C "$checkout" -c advice.detachedHead=false checkout --quiet --detach FETCH_HEAD
        [ "$(git -C "$checkout" rev-parse HEAD)" = "$sha" ] || fail "$name did not resolve to its pin"
        if [ -f "$patch" ]; then git -C "$checkout" apply "$patch"; fi
        mv "$checkout" "$dir"
    fi
    [ -e "$dir/.git" ] || fail "$dir exists but is not a git checkout"
    [ "$(git -C "$dir" rev-parse HEAD)" = "$sha" ] || fail "$dir is not at $name's pin $sha"
    local files=""
    if [ -f "$patch" ]; then files=$(sed -n 's|^+++ b/||p' "$patch" | sort); fi
    local changed
    changed=$(git -C "$dir" diff --name-only HEAD | sort)
    [ "$changed" = "$files" ] || fail "$dir's changed files are not exactly scripts/patches/$name.diff's"
    [ -z "$files" ] && return
    # The patched files must match the pinned files with the patch applied.
    mkdir "$tmp/$name"
    local file
    for file in $files; do
        mkdir -p "$tmp/$name/$(dirname "$file")"
        git -C "$dir" show "HEAD:$file" > "$tmp/$name/$file"
    done
    patch --quiet -p1 -d "$tmp/$name" < "$patch"
    for file in $files; do
        cmp -s "$tmp/$name/$file" "$dir/$file" || fail "$dir/$file differs from its pin plus patch"
    done
}

# Downloads ramp-winit 0.30.15, checks its SHA-256 and unpacks it to $tmp/winit.
winit_base() {
    curl -fsSL "$winit_url" -o "$tmp/winit.crate"
    local sum
    if command -v sha256sum > /dev/null; then
        sum=$(sha256sum "$tmp/winit.crate")
    else
        sum=$(shasum -a 256 "$tmp/winit.crate")
    fi
    [ "${sum%% *}" = "$winit_sha256" ] || fail "ramp-winit-0.30.15.crate SHA-256 is ${sum%% *}"
    mkdir "$tmp/winit"
    tar -xzf "$tmp/winit.crate" -C "$tmp/winit" --strip-components 1
}

if [ "${1:-}" = record-winit ]; then
    [ -d "$parent/winit" ] || fail "no $parent/winit to record"
    [ ! -e "$winit_patch" ] || fail "$winit_patch exists"
    winit_base
    ln -s "$parent/winit" "$tmp/b"
    mv "$tmp/winit" "$tmp/a"
    (cd "$tmp" && diff -ruN -x target -x .cargo-ok a b > "$winit_patch") || [ $? = 1 ] || fail "diff failed"
    echo "wrote $winit_patch"
    exit
fi
[ -z "${1:-}" ] || fail "unknown mode $1"

echo "$pins" | while read -r name url branch sha; do
    if [ -n "$name" ]; then sibling "$name" "$url" "$sha"; fi
done

[ -f "$winit_patch" ] || fail "no $winit_patch: run record-winit next to a working ../winit"
winit_base
patch --quiet -p1 -d "$tmp/winit" < "$winit_patch"
if [ ! -e "$parent/winit" ]; then cp -R "$tmp/winit" "$parent/winit"; fi
diff -rq -x target -x .cargo-ok "$tmp/winit" "$parent/winit" > /dev/null \
    || fail "$parent/winit differs from ramp-winit 0.30.15 plus its patch"

cargo metadata --locked --format-version 1 --manifest-path "$repo/Cargo.toml" > /dev/null
echo "siblings match their pins in $parent"
