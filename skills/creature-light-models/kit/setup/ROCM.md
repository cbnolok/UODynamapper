# ROCm for the RX 7900 XTX: what is supported, and how to set it up

Read on 2026-12-31 on official pages. Each statement has its address. Lines marked "not tested" are conclusions, not facts from a page. Nothing of the kit has been tried on a card yet.

## First, find out what the machine runs

On Linux:

    uname -a; cat /etc/os-release

On Windows:

    winver

Then use the matching part below. `setup/check.py` prints all of it again and tests the card.

## Versions chosen

| | Linux | Windows 11 |
|---|---|---|
| PyTorch | 2.15.0+rocm10.2.0 from AMD's own index | the same |
| ROCm | 10.2.0, comes with the Python packages | the same |
| Python | 3.13 | 3.13 |
| Driver | amdgpu 31.70.1 (31.70.0 and 31.60.0 are supported too) | Adrenalin 26.11.2 |

- ROCm 10.2.0 is the newest release, of 2026-11-18. https://rocm.docs.amd.com/en/latest/release/versions.html
- The RX 7900 XTX (chip name gfx1100) is in the support table of ROCm 10.2.0, with Ubuntu 26.04.1, 24.04.5 and 22.04.5, RHEL 10.3 and 9.9, Windows 11 25H2 and WSL2, and the drivers above. https://rocm.docs.amd.com/en/latest/compatibility/compatibility-matrix.html (page of 2026-08-28)
- AMD supports PyTorch 2.15.0 with it, Python 3.11 to 3.14, on Linux and on Windows. https://rocm.docs.amd.com/en/latest/about/release-notes.html
- Install line: https://rocm.docs.amd.com/projects/ai-ecosystem/en/latest/frameworks/pytorch/install.html
- fp16 and bf16 are listed for this chip family. https://rocm.docs.amd.com/en/latest/reference/precision-support.html
- WSL2 is a "Technology Preview", says AMD's install guide: https://rocm.docs.amd.com/en/latest/install/rocm.html . Prefer real Linux or Windows.

PyTorch 2.16.0 of 2026-12-17 is newer. Its Linux packages for ROCm 10.2 come from the PyTorch project, not from AMD: https://download.pytorch.org/whl/rocm10.2 . Its notes name repairs for the attention code on gfx1100, for hanging matrix products and for convolutions with large workspaces: https://github.com/pytorch/pytorch/releases/tag/v2.16.0 . It is the second choice here, because it is two weeks old and brings the files of every AMD card (about 20 GB unpacked). Take it when `check.py` finds a problem with the first.

## Linux

1. The driver. If `/dev/kfd` and `/dev/dri/renderD*` exist, the kernel's driver is loaded. If not, install amdgpu as AMD's guide says: https://rocm.docs.amd.com/en/latest/install/rocm.html . Ask the owner of the machine before you change a driver.
2. The rights. The user must be in the groups render and video (same guide): `sudo usermod -a -G render,video $LOGNAME`, then log out and in.
3. The environment, from the kit folder. No ROCm on the system is needed. It takes about 8 GB on disk and asks for 35 GB free while it works.

       bash setup/make_env.sh
       env/bin/python setup/check.py --json work/check.json

   It uses uv when that is installed, and then fetches Python 3.13 into env.python if the system has none; otherwise it needs Python 3.13 with pip. All packages are pinned with SHA-256. A stopped run goes on with the same command; its downloads wait in env.cache, which is deleted at the end.
4. Go on only when the check ends with READY.

## Windows

`make_env.sh` does not work there. In a terminal, from the kit folder:

    py -3.13 -m venv env
    env\Scripts\python -m pip install --require-hashes --extra-index-url https://stable.repo.amd.com/rocm/whl-next/ -r setup\lock-windows.txt
    env\Scripts\python setup\check.py --json work\check.json

**These lines were never run on Windows.** lock-windows.txt holds the same versions as the Linux list, with SHA-256 hashes; that all of them exist for Windows was checked, on Linux. AMD's own line, without hashes, is `pip install --index-url https://stable.repo.amd.com/rocm/whl-next/ "torch[device-gfx1100]==2.15.0+rocm10.2.0"`. AMD's install guide (https://rocm.docs.amd.com/en/latest/install/rocm.html) asks to turn off Microsoft Defender Application Guard and Smart App Control, and to remove an old HIP SDK first: ask the owner of the machine before you do that.

For the commands in HANDOFF.md:

- `env/bin/python` is `env\Scripts\python`.
- A loop is written so in PowerShell: `foreach ($m in 'yoso','supermat') { env\Scripts\python models\run.py $m --batch 8 }`
- `tee -a NAME.log` is `Tee-Object -Append NAME.log`.
- `bash setup/make_env.sh --4bit` has no counterpart: setup/lock-4bit.txt names the Linux file of bitsandbytes only, and whether there is one with ROCm for Windows was not looked up. So plan Marigold V2 on Linux.

## Known traps, with their sources

- **Attention.** AMD's release notes of ROCm 10.2.0 list a known issue: the fast attention code (AOTriton) is slower than expected on the RX 7900 series (issue 10098, https://rocm.docs.amd.com/en/latest/about/release-notes.html). PyTorch 2.16.0 names a repair. If `check.py` prints a note or a wrong result for "attention, automatic" or "attention, flash", first try `--load attention=plain` with run.py and bench.py, then the other environment: `bash setup/make_env.sh --from pytorch --env env216`. Compare the times of both with bench.py.
- **The first call of every picture size is slow.** The convolution library compiles its kernels then and keeps them in `~/.cache/miopen`. https://rocm.docs.amd.com/projects/MIOpen/en/latest/conceptual/cache.html . The kit rounds canvas sizes for this reason, and bench.py times the first call apart. Do not judge the speed by the first batch.
- **Do not set MIOPEN_FIND_ENFORCE** unless you want its long search for faster kernels. https://rocm.docs.amd.com/projects/MIOpen/en/latest/conceptual/perfdb.html
- **Choosing a card.** ROCR_VISIBLE_DEVICES on Linux, HIP_VISIBLE_DEVICES on Windows. https://rocm.docs.amd.com/projects/HIP/en/latest/reference/env_variables.html . In PyTorch the cards are called "cuda". The kit uses card 0 only. Some processors have a small graphics unit of their own, and it can be card 0: then check.py ends with NOT READY, "card 0 has only ... GB free", and names the number of the large card. Put `export ROCR_VISIBLE_DEVICES=1` (with that number; PowerShell: `$env:HIP_VISIBLE_DEVICES=1`) before all commands. Other cards beside a good card 0 are only noted.
- **"-1" is not a valid value** of ROCR_VISIBLE_DEVICES: the program stops at once. Seen when the kit was made.
- **A message about libnuma** when PyTorch starts is harmless (AMD's PyTorch page).
- **Several cards.** AMD's older page for Radeon cards asks for slots joined to the processor, with the same number of lanes and PCIe atomics; a card behind the chipset can fail with "HIP error: the operation cannot be performed in the present state". It also advises no more than two computing programs at the same time. https://rocm.docs.amd.com/projects/radeon-ryzen/en/latest/docs/install/installrad/native_linux/mgpu.html . The page belongs to ROCm 7.2 and older; whether it still holds is not known.
- **ONNX Runtime** (only DAViD needs it). AMD's packages for it are for Linux, Python 3.12 and gfx1100 (release notes). The version table of the project itself ends at ROCm 7.2.1: https://onnxruntime.ai/docs/execution-providers/MIGraphX-ExecutionProvider.html . So the kit runs DAViD on the processor.
- **bitsandbytes** (only Marigold V2 needs it, for 4 bits). Version 0.51.0 of 2026-12-11 holds libraries for ROCm 6.4 to 7.15 and takes the nearest lower one; the HIP version of ROCm 10.2.0 is 7.17. https://pypi.org/project/bitsandbytes/0.51.0/ and https://huggingface.co/docs/bitsandbytes/main/en/installation . Expected to work, not tested. BNB_ROCM_VERSION chooses another library. When it is imported it also tries to load a compiled library from Hugging Face; the kit forbids that (HF_HUB_OFFLINE in kitlib.py), and prints a harmless warning instead.
