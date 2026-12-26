//! Reads new region files, keeps the pyramid and its meshes up to date, on a thread of its own.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::Arc,
    time::UNIX_EPOCH,
};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};

use super::{
    DistantView, mesh,
    pyramid::{Cell, Pyramid},
    select,
};
use crate::{
    ColumnSummary, RegionPos, TileKey, TileMesh,
    config::{DISTANT_REGIONS_PER_ROUND, DISTANT_SCAN_INTERVAL},
};

/// Meshes to draw for one view.
type Tiles = Arc<[Arc<TileMesh>]>;

/// Distant tiles around the camera, built on a background thread that ends with this handle.
pub struct DistantTerrain {
    views: Option<Sender<DistantView>>,
    results: Receiver<Tiles>,
    view: Option<DistantView>,
    tiles: Tiles,
}

impl Default for DistantTerrain {
    /// Nothing drawn, and no thread until a view asks for one.
    fn default() -> Self {
        Self {
            views: None,
            results: crossbeam_channel::never(),
            view: None,
            tiles: Arc::default(),
        }
    }
}

impl DistantTerrain {
    /// Asks for the tiles of `view`, or for none. Another world's tiles are dropped at once.
    pub fn set_view(&mut self, view: Option<DistantView>) {
        if self.view == view {
            return;
        }
        let same_world = match (&self.view, &view) {
            (Some(old), Some(new)) => old.directory == new.directory,
            _ => false,
        };
        self.view.clone_from(&view);
        if !same_world {
            self.tiles = Arc::default();
            // Late results of the old world end with its channel.
            self.views = None;
            self.results = crossbeam_channel::never();
        }
        let Some(view) = view else {
            return;
        };
        if self.views.is_none() {
            let (views, requests) = unbounded();
            let (sender, results) = bounded(1);
            let started = std::thread::Builder::new()
                .name("distant-terrain".to_owned())
                .spawn(move || run(&requests, &sender));
            if let Err(error) = started {
                tracing::warn!(%error, "distant terrain is off");
                return;
            }
            self.views = Some(views);
            self.results = results;
        }
        if let Some(views) = &self.views {
            let _ = views.send(view);
        }
    }

    /// Takes finished tiles; true when [`Self::tiles`] changed.
    pub fn poll(&mut self) -> bool {
        let Some(tiles) = self.results.try_iter().last() else {
            return false;
        };
        self.tiles = tiles;
        true
    }

    /// Tiles to draw now.
    #[must_use]
    pub const fn tiles(&self) -> &Tiles {
        &self.tiles
    }

    /// Quads in [`Self::tiles`].
    #[must_use]
    pub fn quads(&self) -> usize {
        self.tiles.iter().map(|mesh| mesh.quads.len()).sum()
    }
}

/// Serves views until their sender is gone, looking for new region files between them.
fn run(views: &Receiver<DistantView>, results: &Sender<Tiles>) {
    let mut builder: Option<Builder> = None;
    let mut wait = DISTANT_SCAN_INTERVAL;
    loop {
        match views.recv_timeout(wait) {
            Ok(view) => {
                let newest = views.try_iter().last().unwrap_or(view);
                match &mut builder {
                    Some(builder) => builder.look(newest),
                    None => builder = Some(Builder::new(newest)),
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(builder) = builder.as_mut().filter(|builder| builder.is_idle()) {
                    builder.scan();
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(builder) = &mut builder else {
            continue;
        };
        let more = builder.read_regions(DISTANT_REGIONS_PER_ROUND);
        wait = if more {
            std::time::Duration::ZERO
        } else {
            DISTANT_SCAN_INTERVAL
        };
        // The newest tiles replace any the frame has not taken; a full channel means it is slow.
        if let Some(tiles) = builder.rebuild()
            && results.send(tiles).is_err()
        {
            return;
        }
    }
}

/// One world's pyramid and the meshes of its current view.
pub(super) struct Builder {
    view: DistantView,
    pyramid: Pyramid,
    waiting: Vec<(RegionPos, u64)>,
    meshes: BTreeMap<TileKey, Arc<TileMesh>>,
    changed: bool,
}

impl Builder {
    pub fn new(view: DistantView) -> Self {
        let mut builder = Self {
            pyramid: Pyramid::open(&view.directory),
            view,
            waiting: Vec::new(),
            meshes: BTreeMap::new(),
            changed: true,
        };
        builder.scan();
        builder
    }

    fn look(&mut self, view: DistantView) {
        if self.view.palette != view.palette {
            self.meshes.clear();
        }
        // Tiles crossing the inner edge leave out the cells inside it.
        for edge in [&self.view, &view] {
            let centre = edge.centre.map(|axis| axis as f32);
            self.meshes
                .retain(|key, _| key.distances(centre).0 >= edge.inner_blocks as f32);
        }
        self.view = view;
        self.changed = true;
    }

    /// Whether every region file listed has been read.
    fn is_idle(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Lists region files written since they were last read, nearest last.
    pub fn scan(&mut self) {
        self.waiting = fs::read_dir(&self.view.directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let region = RegionPos::parse(entry.file_name().to_str()?)?;
                let written = entry.metadata().ok()?.modified().ok()?;
                let time = written.duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64;
                self.pyramid.is_new(region, time).then_some((region, time))
            })
            .collect();
        let centre = crate::ColumnPos::new(self.view.centre[0] >> 4, self.view.centre[1] >> 4);
        self.waiting
            .sort_by_key(|(region, _)| std::cmp::Reverse(region.distance_squared(centre)));
    }

    /// Reads up to `limit` waiting files; true while more wait.
    pub fn read_regions(&mut self, limit: usize) -> bool {
        let start = self.waiting.len().saturating_sub(limit);
        let regions = self.waiting.split_off(start);
        if regions.is_empty() {
            return false;
        }
        for (region, time) in regions.into_iter().rev() {
            // A file rewritten or removed meanwhile is found again by the next scan.
            let Some(columns) =
                crate::disk::read_region(&self.view.directory.join(region.file_name()))
            else {
                continue;
            };
            let cells = columns.into_iter().filter_map(|(index, column)| {
                let summary = ColumnSummary::decode(&column.summary.bytes).ok()?;
                Some((region.column(index), Cell::of(&summary)))
            });
            for key in self.pyramid.admit(region, time, cells) {
                self.forget_around(key);
            }
        }
        if let Err(error) = self.pyramid.save() {
            tracing::warn!(%error, "distant terrain was not saved");
        }
        !self.waiting.is_empty()
    }

    /// Drops a changed tile's mesh and those whose edge walls look at it.
    fn forget_around(&mut self, key: TileKey) {
        for (dx, dz) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            let beside = TileKey {
                x: key.x + dx,
                z: key.z + dz,
                ..key
            };
            self.changed |= self.meshes.remove(&beside).is_some();
        }
        // A tile that was empty has no mesh to remove but may be drawn now.
        self.changed = true;
    }

    /// The view's tiles when they changed since the last call.
    pub fn rebuild(&mut self) -> Option<Tiles> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let selected: BTreeSet<TileKey> = select(&self.view).into_iter().collect();
        self.meshes.retain(|key, _| selected.contains(key));
        for key in &selected {
            self.meshes
                .entry(*key)
                .or_insert_with(|| Arc::new(mesh::mesh(&mut self.pyramid, *key, &self.view)));
        }
        Some(
            self.meshes
                .values()
                .filter(|mesh| !mesh.quads.is_empty())
                .cloned()
                .collect(),
        )
    }
}
