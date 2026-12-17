// The art batch mesh (statics_draw.rs `build_art_batch_mesh`), which the statics' and the mobiles' art, the ground
// cards and the light sprites draw with: four vertices a quad, which the shaders place from their instance alone. A
// vertex's quad and corner come from its index within the mesh, as bevy_pbr's morph targets take theirs (`vertex.index
// - first_vertex_index`), so the mesh's vertex buffer holds nothing the shaders read. Reading the corner and the quad's
// index from the vertex buffer cost 3.6-4.2 ms a pass at zoom 50 (docs/agent_notes/gpu_frame_profile.md).
import bevy_pbr::render::{mesh_bindings::mesh, mesh_functions::get_tag};

// A quad's vertices: corner (x, z) is vertex x + 2 z (static_placement.rs `ART_QUAD_CORNERS`).
const ART_BATCH_QUAD_VERTICES: u32 = 4u;
const ART_BATCH_CORNER_X_BIT: u32 = 1u;
const ART_BATCH_CORNER_Z_SHIFT: u32 = 1u;

struct ArtBatchVertex {
    // The quad's instance: the batch's first instance, which rides in its entity's tag (`ArtBatchMeshes`), plus the
    // quad's index within the batch.
    instance_index: u32,
    // The vertex's corner of the unit quad, (0, 0) to (1, 1).
    corner: vec2<f32>,
}

// The quad and corner of the vertex `vertex_index` (`@builtin(vertex_index)`) of the mesh drawn as `instance_index`
// (`@builtin(instance_index)`).
fn art_batch_vertex(instance_index: u32, vertex_index: u32) -> ArtBatchVertex {
    let local_vertex = vertex_index - mesh[instance_index].first_vertex_index;
    let corner = local_vertex % ART_BATCH_QUAD_VERTICES;
    return ArtBatchVertex(get_tag(instance_index) + local_vertex / ART_BATCH_QUAD_VERTICES,
        vec2<f32>(f32(corner & ART_BATCH_CORNER_X_BIT), f32(corner >> ART_BATCH_CORNER_Z_SHIFT)));
}
