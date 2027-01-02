# Licences

Read at the source on 2026-12-31 and 2027-01-01. This is a reading by an AI coding agent, not legal advice. The user decides.

"Results may be shipped" means: evened frames or maps made with the model, put into the project's data files. The weights themselves are never shipped.

## Models with a runner in the kit

| Model | Licence of the weights | Results may be shipped |
|---|---|---|
| Depth Anything 3 Mono Large | Apache-2.0 on its card, and the LICENSE file of its code | yes |
| RIFE v4.25, motion between frames (in depth/) | MIT | yes |
| Lotus normal D v1.1 | Apache-2.0 on its card; made from Stable Diffusion 2 (Open RAIL++-M) | yes |
| StableNormal turbo (YOSO v1-8-1) | Apache-2.0 on its card; made from Stable Diffusion 2.1 | yes |
| SuperMat | MIT; made from Stable Diffusion 2.1 | yes |
| Marigold IID Lighting v1.1, Marigold normals v1.1 | CreativeML Open RAIL++-M. Clause 6: no rights claimed in the output | yes |
| StableDelight turbo | Apache-2.0 on its card, no licence file | probably; ask the authors before shipping |
| Marigold V2 normals, albedo | Apache-2.0, on Qwen-Image-Edit-2509, Apache-2.0 | yes |
| DAViD normals | MIT | yes |
| NormalCrafter | code MIT, weights Apache-2.0 on the card; made from Stable Video Diffusion, whose own licence may bind | open. Use it to compare; ask the user before shipping |

Pages with the cards, as read (models/manifest.json names the exact revision):

- Depth Anything 3 Mono Large: https://huggingface.co/depth-anything/DA3MONO-LARGE , code https://github.com/ByteDance-Seed/Depth-Anything-3
- RIFE: https://github.com/hzwer/Practical-RIFE
- Lotus normal D v1.1: https://huggingface.co/jingheya/lotus-normal-d-v1-1
- StableNormal turbo: https://huggingface.co/Stable-X/yoso-normal-v1-8-1
- SuperMat: https://huggingface.co/oyiya/SuperMat
- Marigold IID Lighting v1.1: https://huggingface.co/prs-eth/marigold-iid-lighting-v1-1
- Marigold normals v1.1: https://huggingface.co/prs-eth/marigold-normals-v1-1
- StableDelight turbo: https://huggingface.co/Stable-X/yoso-delight-v0-4-base
- Marigold V2: https://huggingface.co/huawei-bayerlab/marigold-v2-0
- its base Qwen-Image-Edit-2509: https://huggingface.co/Qwen/Qwen-Image-Edit-2509
- DAViD: https://github.com/microsoft/DAViD
- NormalCrafter: https://huggingface.co/Yanrui95/NormalCrafter
- Stable Diffusion 2.1, whose picture encoder is used: https://huggingface.co/sd2-community/stable-diffusion-2-1

Open RAIL++-M carries rules of use (no harm to people and the like). Safest reading: they also bind networks made from Stable Diffusion 2, whatever their card says. They do not touch pictures of game creatures.

A small network trained on the output of a Marigold model counts as made from it and carries the same rules.

The add-on light-removal (dx8152/Qwen-Image-Edit-2509-Light_restoration) is Apache-2.0 on its card, like its base. A second one, prithivMLmods/QIE-2511-Studio-DeLight, Apache-2.0 on its card too, needs the newer base Qwen-Image-Edit-2511 (Apache-2.0), which is not in the kit.

## Our own network in train/

Made from our own 3D bodies, Mesh2Motion (CC0) and Google Scanned Objects (CC BY 4.0). The scans ask for a credit line, which must go with whatever is made from them: "Google Scanned Objects, (c) 2020 Google LLC, CC BY 4.0, https://creativecommons.org/licenses/by/4.0/; rendered with changed colours and poses." Details: train/LICENCES.md.

## Not in the kit

| Model | Why |
|---|---|
| MoGe-2, MoGe-3 | CC BY-NC-SA 4.0 since 2026-12-11: no commercial use |
| Depth Anything V2 Base, Large, Giant; Depth Anything 3 Giant, Nested | non-commercial |
| DA3-LARGE-1.1 | its card and its repository say different things |
| UniRelight | research and evaluation only |
| Light the Sprite | no weights published |
| A light-removal add-on for FLUX.2 klein | licence marked "other" |
| DSINE, RGB-X, Careaga and Aksoy's Intrinsic | research only |
| Hunyuan3D-2 delight | its licence does not apply in the European Union, the United Kingdom and South Korea |
| V-RGBX, ShadeNet, Spellcast3D | weights for non-commercial use |
| Lotus-2 | made from FLUX.1-dev, whose licence is non-commercial |
| IDArb, Metric3D v2 | the authors state no licence for the weights |
| NiRNE | pickle files from an uploader who does not look like the authors |
| PBRify NormalV3 (CC0) | gives the relief of a surface, not the shape of a body; only as .pth |
| DiffusionRenderer (Cosmos version, NVIDIA Open Model License) and AlayaInverseRenderer (Apache-2.0 card) | their licences look usable, but they are video networks of 7 billion parameters and 28.9 GB: more than one card holds in half precision. No runner was written. Think of them only if nothing else beats the evening method |

## Code taken from others

- depth/code: the parts of Depth Anything 3 that the network needs, at commit 3d835ec1a5802d64a8b8b15f817a1ab54809bfe4, Apache-2.0, its LICENSE is in the folder. They include parts of Meta's DINOv2 (Apache-2.0), with Meta's headers. addict/ (not the package of that name) and depth_anything_3/utils/logger.py are short stand-ins written here; utils/constants.py is cut to one value and model/__init__.py emptied; the other files are unchanged.
- depth/nets.py holds the network of RIFE, MIT, see depth/LICENSE-RIFE. Its weights were turned from the author's file into depth/rife_v4_25_f16.safetensors.
- models/code/supermat: from https://github.com/hyj542682306/SuperMat , unchanged, MIT, its LICENSE is beside it. It was made there from a file of diffusers, Apache-2.0 (the text is in depth/code/LICENSE).
- models/code/yoso/controlnetvae.py: from https://huggingface.co/Stable-X/yoso-normal-v1-8-1 , two import lines changed, Apache-2.0 (the text is in depth/code/LICENSE), based on diffusers.
- models/nets.py was written for this kit after the published pipelines of the authors.

## Data

- data/frames: pictures of the game's owner, exported from the client files. Do not publish them and do not send them anywhere.
- data/truth: rendered from free models, some under CC BY 4.0. Authors and sources: data/truth/LICENCES.md. Keep that file with the pictures.
