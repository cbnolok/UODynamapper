# Height-aware EC liquid banks

How lava, water and swamp of the Enhanced land stop at a rising bank. It is an **intentional improvement** over the
client's ownership masks ([the traced rules](ec_original_water_code.md)), not client behaviour. The code is
`dynamapper/assets/shaders/world/land/liquid_bank.wesl`; its vertex part has a CPU copy for the terrain cursor
(`bank_vertex` in `render/picking/terrain_cursor.rs`), and both must change together
([parity test](terrain_cursor_surface.md)).

The problem: at map 0 (5744,2928) lava cells at raw height 30 share sloping quads with rock at 37 to 45. The ordinary
coverage of the whole quad makes the lava climb the mountain.

## Rules

- **What is a liquid** comes from the original `UOWaterTerrainLayer` class (the reviewed-liquid flag), never from a list of
  graphics, names or colours. A cell without an EC texture takes no part.
- **Height fade.** The liquid fades from 0.05 world units below its level to the level itself; on the liquid's side the
  distance to the solid cell adds a soft half-cell blend under the crust. A liquid is gone 0.025 above its plane. This
  avoids both a hard cut and a red outline on the rock face.
- **Neighborhood.** It is the coverage mask's own 4x4 cells, from `floor(world - 0.5)`, across chunks. 3x3 cells around the
  owner are not enough: the filtered mask carries a liquid from two cells away, which left lava patches on higher rock.
- **Level ground is not a bank.** A solid cell at or below the liquid keeps its original coverage until the mesh really
  rises, and lower shelves or underwater sand are not pulled up. Removing the liquid wherever the heights match left dry,
  angular patches in flat swamp.
- **Only the liquid's alpha drops.** The solid layers below it, with their own coverage and order, show through. Replacing
  the result with one neighbour's texture was tried and rejected: grey triangles along the bank. Only an all-liquid chunk
  without a solid base takes the neighbouring solid as its base.

## Shape of the bank

Corners at whole heights draw a stepped outline that no normal filter can hide, so the vertex shader moves some:

- A solid vertex beside a lower liquid is eased by 35 % of the local binomial average, at most 0.15 world units either way
  and never below the liquid. Liquid heights stay.
- A liquid vertex that touches higher solid only diagonally moves sideways by up to a quarter cell. The view limits this to
  banks that face away from the camera: moving the corners of a visible rock face opens a gap beside the authored crust.
- Every vertex uses global cell coordinates, so chunk edges agree. Map heights and ownership data do not change.
