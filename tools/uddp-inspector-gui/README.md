# uddp-inspector-gui

This window shows what is inside a package (`.uddp`): its pictures, tables, creature animations and particle effects.
Use it to check a conversion, to find an id, or to save a picture.

![Enhanced land materials with the layers and the texture of the selected one](../docs/images/tool-uddp-texture-inspector.webp)

## Open a package

Press **Open UDDP…**, or give the file on the command line:

```sh
uddp-inspector-gui uddp/tex_art_ec.uddp
```

Some packages need others to show their pictures: item metadata needs the art and land packages, effects need
`hues.uddp` for their colours. They are found in the same folder. **Package folder…** names another one.

## Views

Pick a **View Mode** on the left; only those the package supports are offered. The filter box (`Ctrl+F`) takes an id, a
hash or a name. The arrow keys, or `F3` and `Shift+F3`, move through the entries. **Hide empty entries** is on at first.

| View | Shows |
| --- | --- |
| **Package** | The raw entries: id or path hash, type, compression, size |
| **Virtual** | The contents by game id: land and items, gumps, light shapes, map and statics blocks, paperdoll frames, auxiliary textures. In Enhanced land packages, **Virtual Grouping** switches between textures and terrain materials |
| **CC Mobile Anim**, **EC Mobile Anim** | Creatures and characters by body, action and direction |
| **Effects** | Enhanced particle effects |

Select an entry to see its details and picture. **Tile View** and **Full Atlas** switch between the picture and the whole
page it is stored on. **Open Image Window** opens a viewer with zoom (Shift or Ctrl with the wheel).

- **Export** saves the picture as BMP, PNG or WebP.
- **Extract**, in the **Package** view, saves the entry's own bytes, unpacked.

## Animations

![A creature animation with its action tree, storage details and playback controls](../docs/images/tool-uddp-animation-inspector.webp)

Play a clip, step through its frames, change its speed, and open the frame or its atlas page in a window.

- **In-betweens** previews the frames Dynamapper can generate between the stored ones (x2 or x4). It needs a GPU.
- **Stride** is the ground a creature covers in one step cycle, in tiles. Dynamapper uses it to keep the feet from
  sliding. The panel shows the stride of the selected clip.
- **Strides…** opens a table of the walk and run clips that need measuring; tick **unchanged** to see the others.
  **Measure changed** measures the new and changed ones, **Measure all** every one, which takes tens of minutes. The
  result goes into the package or into another file.

## Effects

![The texture list of the effects package with a fire texture](../docs/images/tool-uddp-effects.webp)

| Tab | Shows |
| --- | --- |
| **Overview** | Counts and package information |
| **Collection**, **Tileart**, **Sequence frames** | Effect definitions by where the client uses them: the effect list, items, animation frames |
| **Systems** | The particle systems |
| **Textures** | Their textures, with mip levels and transparency |

A selected effect plays in the **Preview**: pause it, move along the timeline, restart it with other random values,
choose the level of detail, or give it an item colour.

## See also

- [Package formats](../../docs/dev_wiki/UDDP_FORMATS.md), for what the entries mean.
- [`udd-cli tool`](../udd-conv-cli/README.md#udd-cli-tool), to unpack, check or edit packages on the command line.
- [uocf-editor-gui](../uocf-editor-gui/README.md), to look at the client files themselves.
