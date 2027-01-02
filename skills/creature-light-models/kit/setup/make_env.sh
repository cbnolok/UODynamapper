#!/usr/bin/env bash
# Makes the Python environment in env/ of the kit. Linux only; for Windows see setup/ROCM.md.
#   bash setup/make_env.sh                 PyTorch 2.15.0 for ROCm 10.2.0 from AMD, for the RX 7900 XTX
#   bash setup/make_env.sh --from pytorch  PyTorch 2.16.0 for ROCm 10.2 from the PyTorch project: newer, but it brings the files of every card
#   bash setup/make_env.sh --from cpu      PyTorch 2.16.0 without a card, to try the kit
#   --env FOLDER  another place.   --4bit  also bitsandbytes, only for Marigold V2 (can be added to a finished environment)
# Python 3.13: with uv it is fetched into FOLDER.python when the system has none; without uv it must be installed.
# All packages are pinned with hashes. Only FOLDER, FOLDER.python and, while it works, FOLDER.cache and FOLDER.unfinished are written.
# A stopped run goes on with the same command: the downloads are kept, the half-made environment is made again.
set -euo pipefail
kit="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; from=amd; env="$kit/env"; py=3.13; four=
while [ $# -gt 0 ]; do case "$1" in --from) from="${2:-}"; shift; [ $# -gt 0 ] && shift;; --env) env="${2:?--env needs a folder}"; shift 2;; --4bit) four=1; shift;; *) sed -n '2,10p' "$0"; exit 2;; esac; done
case "$from" in
  amd)     index=https://stable.repo.amd.com/rocm/whl-next/;         need=35;;
  pytorch) index=https://download.pytorch.org/whl/rocm10.2;          need=45;;
  cpu)     index=https://download.pytorch.org/whl/cpu;               need=5;;
  *) echo "--from amd, pytorch or cpu" >&2; exit 2;;
esac
[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || { echo "Only for Linux on x86-64. See setup/ROCM.md." >&2; exit 1; }
mkdir -p "$(dirname "$env")"; env="$(cd "$(dirname "$env")" && pwd)/$(basename "$env")"
export UV_CACHE_DIR="$env.cache" UV_PYTHON_INSTALL_DIR="$env.python" UV_PYTHON_INSTALL_BIN=0
install() {   # LOCK INDEX [OPTION]
  if command -v uv >/dev/null; then uv pip install --python "$env/bin/python" --require-hashes ${2:+--index "$2" --index-strategy unsafe-best-match} ${3:-} -r "$1"
  else "$env/bin/python" -m pip install --cache-dir "$env.cache" --require-hashes ${2:+--extra-index-url "$2"} ${3:-} -r "$1"; fi
}
complete=
stopped() { [ -n "$complete" ] || echo "Not finished. Repeat the command to go on, or delete $env and $env.* to give up." >&2; }
if [ -x "$env/bin/python" ] && [ ! -e "$env.unfinished" ] && [ -n "$four" ]; then
  trap stopped EXIT; install "$kit/setup/lock-4bit.txt" "" --no-deps; rm -rf "$env.cache"; complete=1; echo "Done: bitsandbytes is in $env."; exit
fi
if [ -e "$env" ]; then
  [ -e "$env.unfinished" ] || { echo "$env is there already and finished. Delete it first, or choose another place with --env." >&2; exit 1; }
  echo "An earlier run did not finish: $env is made again."; rm -rf "$env"
fi
free=$(df -BG --output=avail "$(dirname "$env")" | tail -1 | tr -dc 0-9); kept=0; [ ! -d "$env.cache" ] || kept=$(du -sBG "$env.cache" | cut -f1 | tr -dc 0-9)
[ $((free + kept)) -ge "$need" ] || { echo "$free GB free, $((need - kept)) needed." >&2; exit 1; }
trap stopped EXIT; touch "$env.unfinished"
if command -v uv >/dev/null; then uv venv --quiet --python "$py" "$env"
elif command -v "python$py" >/dev/null; then "python$py" -m venv "$env"
else rm -f "$env.unfinished"; complete=1; echo "Neither uv nor python$py found. Install one of them (uv: https://docs.astral.sh/uv/)." >&2; exit 1; fi
install "$kit/setup/lock-$from.txt" "$index"
if [ -n "$four" ]; then install "$kit/setup/lock-4bit.txt" "" --no-deps; fi
rm -rf "$env.cache" "$env.unfinished"; complete=1
echo; echo "Done. Next, from the kit folder: $env/bin/python setup/check.py --json work/check.json"
