#!/usr/bin/env python3
"""Check the instructions behind the Enhanced Client's liquid coordinates and filters (results/uosa_terrain_layers.md),
and that the Kingdom Reborn client has the same ones.

usage: liquid_stage_evidence.py /path/to/UOSA.exe|UOKR.exe        (needs objdump; the client is read, never run)

Prints each claim with its instructions, and exits with 1 when one differs. Refuses an executable whose hash is not one
of BUILDS, as the addresses hold for one build only."""

import hashlib
from pathlib import Path
import struct
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from pe_inspect import PeImage  # noqa: E402

# SHA-256 -> the executable and its PE file version.
BUILDS = {
    "5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50": "UOSA.exe 4.0.102.3",
    "9692f6ae95dd55338985caabf247f3a2490ba2ef4d0cfe2d75694b56ba65e3dd": "UOSA.exe 4.0.115.0",
    "1b802e5c00f3bf89a771778b9c6c57406be0703808eeb4cd983e2f5baa348a43": "UOKR.exe 2.58.0.6",
}
# The constants read below, in 4.0.102.3: the 1 of the texture matrix, the luminance scale.
CONSTANTS = {0xc981c8: 1.0, 0xc9b2bc: 0.4}
# The longest x86 instruction.
INSTRUCTION_BYTES = 15
# (claim, its instructions: (address in 4.0.102.3, address in 4.0.115.0 or None, the instruction))
CLAIMS = [
    ("the binder asks for two coordinates of the product (D3DTTFF_COUNT2)", [
        (0x58e0d4, 0x58f1e4, "mov DWORD PTR [eax+0x11c],0x2")]),
    ("the texture matrix begins at +0x18 with the transform's first entry", [
        (0x58e120, 0x58f230, "fld DWORD PTR [esi]"),
        (0x58e125, 0x58f235, "fstp DWORD PTR [ecx+0x18]")]),
    ("the constants of both rows go into its THIRD row (_31 at +0x38, _32 at +0x3c)", [
        (0x58e12e, 0x58f23e, "fld DWORD PTR [esi+0x8]"),
        (0x58e136, 0x58f246, "fstp DWORD PTR [ecx+0x38]"),
        (0x58e145, 0x58f255, "fld DWORD PTR [esi+0x14]"),
        (0x58e14d, 0x58f25d, "fstp DWORD PTR [ecx+0x3c]")]),
    ("its fourth row is 0 (_41 at +0x48, _42 at +0x4c)", [
        (0x58e131, 0x58f241, "movss DWORD PTR [ecx+0x48],xmm0"),
        (0x58e148, 0x58f258, "movss DWORD PTR [ecx+0x4c],xmm0")]),
    ("the second row's constant starts from 1 (transform mode 2)", [
        (0x6927f3, None, "movss xmm1,DWORD PTR ds:0xc981c8")]),
    ("technique 0 generates the camera-space reflection vector, three components", [
        (0x598fc7, None, "mov DWORD PTR [eax+0xe8],0x30000")]),
    ("the snow's environment takes the same binder and vector", [
        (0x598674, None, "call 0x58dfc0"),
        (0x598688, None, "mov DWORD PTR [eax+0xe8],0x30000")]),
    ("the bump's op is D3DTOP_BUMPENVMAP, terrain then item water", [
        (0x598b33, 0x599d73, "mov DWORD PTR [eax+0xc0],0x16"),
        (0x59bead, 0x59d0ed, "mov DWORD PTR [eax+0xc0],0x16")]),
    ("the luminance scale is loaded too, which that op does not read", [
        (0x598d82, None, "movss xmm1,DWORD PTR ds:0xc9b2bc")]),
    ("the environment repeats (address bits 3), terrain then item water", [
        (0x598ece, 0x59a10e, "or WORD PTR [esi+0x4],0x3000"),
        (0x59c28d, 0x59d4cd, "or WORD PTR [esi+0x4],0x3000")]),
    ("the binder takes the filter from bits 8 to 11 of a map's flags", [
        (0x58e021, None, "movzx eax,BYTE PTR [esi+0x5]"),
        (0x58e025, None, "and eax,0xf")]),
    ("every terrain map gets filter 1 (linear, linear, no mip level) and repeats", [
        (0x461594, None, "and ax,0xf1ff"),
        (0x461598, None, "or ax,0x3100")]),
    ("an item's further maps, its water's environment and foam, get filter 0 (point)", [
        (0x45e231, None, "and ecx,0xf0ff")]),
]
# The same in UOKR.exe 2.58.0.6: (claim, its instructions).
KR_CLAIMS = [
    ("the constants of both rows go into the texture matrix's third row, and its fourth row is 0", [
        (0x543e80, "fld DWORD PTR [edi+0x8]"),
        (0x543e83, "movss DWORD PTR [esi+0x48],xmm0"),
        (0x543e88, "fstp DWORD PTR [esi+0x38]"),
        (0x543e97, "fld DWORD PTR [edi+0x14]"),
        (0x543e9a, "movss DWORD PTR [esi+0x4c],xmm0"),
        (0x543e9f, "fstp DWORD PTR [esi+0x3c]")]),
    ("the terrain's water, the item water and the snow bind their environment so, with the reflection vector", [
        (0x54a5f9, "call 0x543df0"),
        (0x54a637, "push 0x30000"),
        (0x54c834, "call 0x543df0"),
        (0x54c88d, "push 0x30000"),
        (0x54a26b, "call 0x543df0"),
        (0x54a278, "push 0x30000")]),
    ("every terrain map gets filter 1 and repeats", [
        (0x41f894, "and ax,0xf1ff"),
        (0x41f898, "or ax,0x3100")]),
]


def instruction(executable, address):
    """The instruction at `address`, its spaces single."""
    listing = subprocess.run(["objdump", "-d", "-Mintel", "--no-show-raw-insn", f"--start-address={address:#x}",
        f"--stop-address={address + INSTRUCTION_BYTES:#x}", executable], capture_output=True, text=True, check=True)
    line = next(line for line in listing.stdout.splitlines() if line.strip().startswith(f"{address:x}:"))
    return " ".join(line.split(":", 1)[1].split())


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    executable = sys.argv[1]
    data = Path(executable).read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    build = BUILDS.get(digest)
    if build is None:
        sys.exit(f"unknown build, sha256 {digest}")
    print(f"{build}, sha256 {digest}")
    first_build = build == "UOSA.exe 4.0.102.3"
    claims = KR_CLAIMS
    if build.startswith("UOSA.exe"):
        claims = [(claim, [(a if first_build else b, expected) for a, b, expected in instructions])
            for claim, instructions in CLAIMS]
    wrong = 0
    for claim, instructions in claims:
        found = [(address, expected) for address, expected in instructions if address is not None]
        if not found:
            continue
        print(f"\n{claim}")
        for address, expected in found:
            actual = instruction(executable, address)
            wrong += actual != expected
            print(f"  {address:#x}  {actual}" + ("" if actual == expected else f"   EXPECTED {expected}"))
    if first_build:
        image = PeImage(data)
        for address, expected in CONSTANTS.items():
            value, = struct.unpack_from("<f", data, image.va_to_offset(address, 4))
            wrong += abs(value - expected) > 1e-6
            print(f"\nconstant {address:#x} = {value:g}")
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()
