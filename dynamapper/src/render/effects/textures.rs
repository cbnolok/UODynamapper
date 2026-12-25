//! The textures of the effects on the GPU: an array for each of effect-player's texture classes.

use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_resource::{
    Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use effect_player::textures::{LayerData, LayerFormat, TEXTURE_CLASSES, TextureClass, TextureLayers};

/// How many bytes of layers are handed to the GPU at once: the frame drawn meanwhile then waits for no more.
const UPLOAD_BATCH_BYTES: usize = 4 << 20;

/// The texture arrays, in the order of `TEXTURE_CLASSES`.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct EffectTextures(pub(super) [TextureView; TEXTURE_CLASSES.len()]);

impl EffectTextures {
    /// Makes the arrays and uploads `uploads`, the layers that `layers` counts.
    pub(super) fn upload(
        device: &RenderDevice,
        queue: &RenderQueue,
        layers: &TextureLayers,
        uploads: &[LayerData],
    ) -> Self {
        let arrays: [Texture; TEXTURE_CLASSES.len()] =
            std::array::from_fn(|class| make_array(device, TEXTURE_CLASSES[class], layers.layer_count(class)));
        let mut waiting_bytes = 0;
        for upload in uploads {
            write_layer(queue, &arrays[upload.class], upload);
            waiting_bytes += upload.mips.iter().map(|mip| mip.bytes.len()).sum::<usize>();
            if waiting_bytes >= UPLOAD_BATCH_BYTES {
                // The writes go to the GPU with the next submission, whoever makes it.
                queue.submit([]);
                waiting_bytes = 0;
            }
        }
        queue.submit([]);
        Self(arrays.map(|array| {
            array.create_view(&TextureViewDescriptor {
                dimension: Some(TextureViewDimension::D2Array),
                ..default()
            })
        }))
    }
}

/// The values are used as they are stored: the client works on them so.
fn texture_format(format: LayerFormat) -> TextureFormat {
    match format {
        LayerFormat::Bc7 => TextureFormat::Bc7RgbaUnorm,
        LayerFormat::Bc3 => TextureFormat::Bc3RgbaUnorm,
        LayerFormat::Bc1 => TextureFormat::Bc1RgbaUnorm,
        LayerFormat::Rgba8 => TextureFormat::Rgba8Unorm,
    }
}

fn make_array(device: &RenderDevice, class: TextureClass, layer_count: u32) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some("effect_texture_array"),
        size: Extent3d {
            width: class.size,
            height: class.size,
            // An array that no texture needs is bound all the same.
            depth_or_array_layers: layer_count.max(1),
        },
        mip_level_count: class.size.ilog2() + 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: texture_format(class.format),
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn write_layer(queue: &RenderQueue, array: &Texture, upload: &LayerData) {
    let size = Extent3d { depth_or_array_layers: 1, ..array.size() };
    for (mip, level) in upload.mips.iter().zip(0..) {
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: array,
                mip_level: level,
                origin: Origin3d { z: upload.layer, ..Origin3d::ZERO },
                aspect: TextureAspect::All,
            },
            &mip.bytes,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip.bytes_per_row),
                rows_per_image: Some(mip.rows),
            },
            // Whole blocks, also where the level is smaller than one.
            size.mip_level_size(level, TextureDimension::D2).physical_size(array.format()),
        );
    }
}
