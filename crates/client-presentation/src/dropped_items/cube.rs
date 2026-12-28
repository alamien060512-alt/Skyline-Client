//! The six face textures of a cube-kind block, as one item model.

use std::sync::Arc;

use assets::{BlockFace, NetworkIdMode, RuntimeAssets, VisualKind};
use render_model::{DroppedItemCube, MAX_ITEM_SPRITE_SIDE, dropped_item::material_tile};

use super::tint_rgba;

/// Builds a unit cube from a cube-kind block's six face textures, or `None` for other kinds.
pub(super) fn block_cube(
    assets: &RuntimeAssets,
    mode: NetworkIdMode,
    id: u32,
) -> Option<DroppedItemCube> {
    let block = assets.resolve(mode, id);
    if !block.is_known() || block.kind() != VisualKind::Cube {
        return None;
    }
    let mut tile_size = None;
    let mut faces: Vec<Arc<[u8]>> = Vec::with_capacity(6);
    let mut tints = [0_u32; 6];
    for (index, face) in BlockFace::ALL.into_iter().enumerate() {
        let material = assets.material(block.face(face).material_id());
        let page = assets
            .texture_pages()
            .get(material.texture.page() as usize)?;
        let mip = page.texture.mips.first()?;
        let size = mip.size;
        if size == 0 || size > MAX_ITEM_SPRITE_SIDE || *tile_size.get_or_insert(size) != size {
            return None;
        }
        let bytes = (size * size * 4) as usize;
        if bytes.checked_mul(BlockFace::ALL.len())? > assets::texture::policy::MAX_SUBSCRIBER_BYTES
        {
            return None;
        }
        let start = material.texture.layer() as usize * bytes;
        let texels = mip.rgba8.get(start..start + bytes)?;
        let (pixels, tint) = material_tile(texels, tint_rgba(material.flags), material.flags);
        faces.push(pixels);
        tints[index] = tint;
    }
    Some(DroppedItemCube {
        tile: tile_size?,
        faces: faces.try_into().ok()?,
        tints,
    })
}
