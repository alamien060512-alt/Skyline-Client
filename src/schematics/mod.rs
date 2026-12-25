//! Litematica-compatible schematics: `.litematic` and Sponge `.schem`.
pub mod convert;
pub mod litematic;
pub mod placement;
pub mod schem;

use crate::world::block::{BlockId, registry};
use anyhow::{Result, bail};
use glam::IVec3;
use std::path::Path;

/// Blocks we refuse to exceed; keeps hostile files from exhausting memory.
pub const MAX_VOLUME: usize = 64 << 20;

#[derive(Clone)]
pub struct Schematic {
    pub name: String,
    pub author: String,
    pub size: IVec3,
    pub palette: Vec<BlockId>,
    /// `y * size.z * size.x + z * size.x + x`.
    pub blocks: Vec<u16>,
}

impl Schematic {
    pub fn new(name: &str, size: IVec3) -> Result<Self> {
        let volume = checked_volume(size)?;
        Ok(Self { name: name.into(), author: String::new(), size, palette: vec![BlockId::AIR], blocks: vec![0; volume] })
    }
    pub fn index(&self, p: IVec3) -> usize {
        ((p.y * self.size.z + p.z) * self.size.x + p.x) as usize
    }
    pub fn contains(&self, p: IVec3) -> bool {
        p.cmpge(IVec3::ZERO).all() && p.cmplt(self.size).all()
    }
    pub fn get(&self, p: IVec3) -> BlockId {
        if self.contains(p) { self.palette[self.blocks[self.index(p)] as usize] } else { BlockId::AIR }
    }
    pub fn set(&mut self, p: IVec3, id: BlockId) -> Result<()> {
        let slot = match self.palette.iter().position(|b| *b == id) {
            Some(i) => i,
            None => {
                if self.palette.len() > usize::from(u16::MAX) {
                    bail!("schematic uses too many block states");
                }
                self.palette.push(id);
                self.palette.len() - 1
            }
        };
        let i = self.index(p);
        self.blocks[i] = slot as u16;
        Ok(())
    }
    pub fn iter(&self) -> impl Iterator<Item = (IVec3, BlockId)> + '_ {
        let s = self.size;
        self.blocks.iter().enumerate().map(move |(i, v)| {
            let i = i as i32;
            (IVec3::new(i % s.x, i / (s.x * s.z), i / s.x % s.z), self.palette[*v as usize])
        })
    }
    pub fn block_count(&self) -> usize {
        let air: Vec<bool> = {
            let r = registry();
            self.palette.iter().map(|b| r.props(*b).is_air()).collect()
        };
        self.blocks.iter().filter(|b| !air[**b as usize]).count()
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let fallback = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut s = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
            Some("litematic") => litematic::read(&bytes)?,
            Some("schem") => schem::read(&bytes)?,
            _ => bail!("{} is not a .litematic or .schem file", path.display()),
        };
        if s.name.is_empty() {
            s.name = fallback;
        }
        Ok(s)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = match path.extension().and_then(|e| e.to_str()) {
            Some("schem") => schem::write(self)?,
            _ => litematic::write(self)?,
        };
        crate::storage::paths::write_atomic(path, &bytes)?;
        Ok(())
    }
}

pub fn checked_volume(size: IVec3) -> Result<usize> {
    if size.cmple(IVec3::ZERO).any() || size.cmpgt(IVec3::splat(4096)).any() {
        bail!("invalid schematic size {size}");
    }
    let v = size.x as usize * size.y as usize * size.z as usize;
    if v > MAX_VOLUME {
        bail!("schematic is too large ({v} blocks)");
    }
    Ok(v)
}

/// Copies a world selection (inclusive corners) into a schematic.
pub fn capture(world: &crate::world::ClientWorld, a: IVec3, b: IVec3, name: &str, author: &str) -> Result<Schematic> {
    let (lo, hi) = (a.min(b), a.max(b));
    let mut s = Schematic::new(name, hi - lo + 1)?;
    s.author = author.into();
    for y in 0..s.size.y {
        for z in 0..s.size.z {
            for x in 0..s.size.x {
                let p = IVec3::new(x, y, z);
                if !world.is_loaded(lo + p) {
                    bail!("part of the selection is not loaded");
                }
                s.set(p, world.block(lo + p))?;
            }
        }
    }
    Ok(s)
}

#[cfg(test)]
pub(crate) fn sample() -> Schematic {
    use crate::world::block::{StateValue, registry_mut};
    let mut s = Schematic::new("Sample", IVec3::new(5, 4, 3)).unwrap();
    let ids: Vec<BlockId> = {
        let mut r = registry_mut();
        let log = |a: &str| [("pillar_axis".to_string(), StateValue::String(a.into()))].into();
        vec![r.intern("stone", Default::default()), r.intern("oak_log", log("x")), r.intern("oak_log", log("z")), r.intern("glass", Default::default())]
    };
    for (i, p) in s.clone().iter().map(|(p, _)| p).enumerate() {
        if i % 4 != 3 {
            s.set(p, ids[i % ids.len()]).unwrap();
        }
    }
    s
}
