#!/bin/sh
# fetch.sh [FOLDER]: the free models, about 480 MB in all, each in its own new folder (default ../dl). Needs git, curl, unzip, sha256sum. No login. Licences: ../LICENCES.md
set -eu
here=$(cd "$(dirname "$0")" && pwd); dl=${1:-$here/../dl}; mkdir -p "$dl"; dl=$(cd "$dl" && pwd)
repo() {   # NAME URL COMMIT; the wanted paths come on standard input
  [ -e "$dl/$1.done" ] && { echo "$1 is there"; return; }; rm -rf "$dl/$1"      # a folder without its mark comes from a download that failed
  git clone -q --filter=blob:none --no-checkout "$2" "$dl/$1"; git -C "$dl/$1" config core.sparseCheckout true; git -C "$dl/$1" config core.sparseCheckoutCone false; cat > "$dl/$1/.git/info/sparse-checkout"; git -C "$dl/$1" -c core.hooksPath=/dev/null checkout -q "$3"; touch "$dl/$1.done"
}
printf '/LICENSE-CC0.MD\n/LICENSE-MIT.MD\n/README.md\n/static/assets/\n!/static/assets/human/variations/bunny.glb\n!/static/assets/human/variations/sintel.glb\n!/static/assets/human/variations/jay.glb\n!/static/assets/human/variations/sophia.glb\n!/static/assets/fox/variations/cat.glb\n' | repo m2m-app https://github.com/Mesh2Motion/mesh2motion-app.git 342da14956893dab0d2a4687588c2ce09f423e01
repo m2m-assets https://github.com/Mesh2Motion/mesh2motion-assets.git 5f5b23426cca0de00093cd6ac81797cf95644278 < "$here/m2m-assets.paths"
while read -r sum name; do
  [ -e "$dl/gso-$name.done" ] && continue; rm -rf "$dl/gso-$name"
  mkdir "$dl/gso-$name"; curl -fsS --retry 3 -o "$dl/gso-$name/m.zip" "https://fuel.gazebosim.org/1.0/GoogleResearch/models/$name/tip/$name.zip"; echo "$sum  $dl/gso-$name/m.zip" | sha256sum -c --quiet || { echo "$name has changed: look at its licence again before using it"; exit 1; }
  mkdir "$dl/gso-$name/x"; unzip -q "$dl/gso-$name/m.zip" -d "$dl/gso-$name/x"; touch "$dl/gso-$name.done"
done < "$here/gso.sums"
echo done: "$dl"
