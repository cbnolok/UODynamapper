# Models of the rendered test set

Read at the source on 2026-12-31. For tests only; nothing here is meant to be shipped. Whoever passes on models or renders must keep the attributions of the CC BY models.

| Body | Model | Author | Licence, and where it says so |
|---|---|---|---|
| brute | Body Male - Realistic, Human Base Meshes 1.4.1 | Dan Ulrich, Blender Studio | CC0: asset data of the collection and the README text inside the .blend. download.blender.org/demo/asset-bundles/human-base-meshes/ |
| villager | Body Female - Realistic, same bundle | Dan Ulrich, Blender Studio | CC0, same |
| yeti | Yeti, MayaExport/glTF | Babylon.js Assets (no single author named) | CC BY 4.0: README and LICENSE of github.com/BabylonJS/Assets, "unless specified otherwise in the asset folder"; the folder says nothing else |
| fox | Fox | PixelMannen (model); tomkranis (rig, animation); @AsoboStudio and @scurest (glTF) | CC0 (model), CC BY 4.0 (rig, animation, conversion): Models/Fox/README.md of github.com/KhronosGroup/glTF-Sample-Assets |
| bull | Schleich_Hereford_Bull | Google LLC, 2020 (Google Scanned Objects) | CC BY 4.0: metadata.pbtxt in the archive and the model's page data, fuel.gazebosim.org/1.0/GoogleResearch/models/ |
| pinto | Breyer_Horse_Of_The_Year_2015 | same | same |
| hydra | Animal_Planet_Foam_2Headed_Dragon | same | same |
| tyrant | Dino_3 | same | same |

- The .blend also holds a text "License" about the Rain Rig (CC BY 4.0, Blender Foundation). The Rain Rig is not used here.
- The scans show toys. The licence covers the scans; names and designs belong to the toy makers.

## Changes

- All: scaled, turned, surface displaced, paint varied, gain and saturation changed, rendered.
- brute, villager: reshaped, rigged, posed; clothes, hair and all paint made by scripts/creatures.py.
- bull, pinto, hydra, tyrant: rigged and posed.
- yeti: posed on its own skeleton; joint indices with weight zero repaired.
- fox: its own animations Walk and Survey, mesh subdivided.

## Downloads, SHA-256

    811f43accbb31a88266d932f8f5563b2d13586fca0ba2693aad1f5fe582b3515  human-base-meshes-bundle-v1.4.1.zip
    664f74ee42e11dbf6bc45a7c29a3085369429478b2051e3b7028882e6663818a  Yeti.gltf
    edecbf8dc5aa0541d947a7705259c148ed86795411f378380950bece550558d6  Yeti.bin
    c3cff5668af169d350b19fa3dc2b0125e4ab4c5c3a2f8a3fc8a7ca5fbb7b80b3  Yeti_NewUVs_YetiMat_BaseColor.png
    eb544f98dbe26b55154075b7c929da8fa24aff3859e3b8e08d5a9c262bf23b42  Yeti_NewUVs_YetiMat_Normal.png
    5c090eb08886a5ed80d97f8860ec7270392702c0a8b146774eb44c7a9803a7e4  Yeti_NewUVs_YetiMat_OcclusionRoughMetal.png
    d97044e701822bac5a62696459b27d7b375aada5de8574ed4362edbba94771f7  Fox.glb
    54fd2c88e507f4fbde3cb7eeec67d4156ff812e0df6ecf8bf64bd0c3fe352630  Schleich_Hereford_Bull.zip
    d1c1730f31821331aa894fbf7711ff2cf9a498df60e44c6b57a5b3adc51d839f  Breyer_Horse_Of_The_Year_2015.zip
    8a96ce7e585079d7cef6fae0b16ff8689ee125489b1dc621a95136ae5b9368a7  Animal_Planet_Foam_2Headed_Dragon.zip
    fb20ce27d528913074cf039ad6c0e49a524f7e9fbb8b6448848c2169acb95dff  Dino_3.zip

(hydra is Animal_Planet_Foam_2Headed_Dragon, tyrant is Dino_3. The hashes were taken here after the download; the sites publish none that were compared.)

## Not used

- BrainStem (Khronos samples): under the Poser licence, not a free one.
- CesiumMan: CC BY 4.0 with a trademark logo; not needed. Schleich_Allosaurus, Schleich_Lion_Action_Figure (Google Scanned Objects): downloaded, not needed. All three deleted.
- Dragon from the Babylon.js assets (tarisland_dragon): looks like the property of a game; the CC BY claim is doubtful.
- Scans of film and comic characters; sources under CC BY-SA or NC; Mixamo.
