# Classic static translucency

How the Classic client weighs translucent art, and which sprites take those weights here. Translucent art is drawn at
3/4 source, and at 1/4 source when it is also Foliage. Only sprites drawn from Classic (legacy) art take the weight.

## Original executable evidence

Source: `classic_7.0.103.0_client.exe` (PE version 7.0.102.3 despite the name; SHA-256
`4d857f2f5f8bf350bc50a87ee66b2236bfa480e712e9546c740ff04f9106690a`), read, never run.

| Address | What it is |
|---|---|
| `0x0044e3a0` | Object art dispatcher; keeps flags `0x60008` (Translucent 0x8, Foliage 0x20000, PartialHue 0x40000) |
| `0x00afb748` | Tiledata array pointer, 0x30-byte records in memory |
| `0x005d8000` | Blitter for Translucent: 3/4 source + 1/4 destination |
| `0x005d8050` | Blitter for Foliage + Translucent: the same with the two swapped, 1/4 source + 3/4 destination |
| `0x007469f0`, `0x007469f4` | Masks M1, M2, clearing one and two low bits a channel (RGB555: 0x7bde, 0x739c) |

PartialHue keeps the same weights. Hue and explicit object overrides take other paths. Per pixel:

```
output = ((((destination & M2) + (source & M2)) >> 1)
          + (source & M1)) >> 1;
output |= 1;
```

The client truncates 5-bit channels and forces the packed low bit. GPU blending with the same weights does not
reproduce that quantisation, nor is identical gamma-space composition established.

ClassicUO's `ProcessAlpha` uses 178/255 for Translucent; that is not the original blitter's weight. The two blitters are
code labels without defined Ghidra functions: follow the dispatcher to reach them.

## In the renderer

`static_sprite_opacity` (`render/statics/static_batches.rs`) gives the weight as instance opacity, for collection and
picking alike. It applies to sprites drawn from Classic art, flat ones included; EC world art keeps opacity 1, and EC
material surfaces compose their own masks. Opacity below one sends the sprite to the blended pass
([art alpha passes](art_alpha_passes.md)); changing the instance colour alone would leave it opaque. Its projected
shadow takes the same factor. Test: `legacy_translucency_follows_original_foliage_and_source_dispatch`.

## Fixtures

- Graphics 8109 at `(5423,1490,0)` and 8134 at `(5423,1491,1)` on map 0, both hue 33: red dungeon effects that take the
  weight. Their EC world art is an 8x8 placeholder, which must not take it.
- The wave-like mark near `(1445,1790)` on map 0 is graphic 6061 at `(1447,1790,-5)`. It is in the original art, is not
  Translucent, and needs no fix.
