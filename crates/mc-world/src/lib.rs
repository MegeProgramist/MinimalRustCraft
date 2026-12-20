//! Canonical shared world model and procedural overworld generation.
//!
//! The generator is deterministic per seed and produces vanilla-shaped chunk
//! columns (24 sections from Y=-64 to Y=319): continents, oceans, beaches,
//! hills/mountains, temperature/humidity biomes, oak/birch/spruce trees and
//! bedrock. It is an original procedural generator, not a port of Mojang's
//! density-function worldgen.

pub const WORLD_MIN_Y: i32 = -64;
pub const WORLD_HEIGHT: i32 = 384;
pub const SECTION_COUNT: usize = 24;
/// Sea level: water fills up to `SEA_LEVEL - 1` (Y=62).
pub const SEA_LEVEL: i32 = 63;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Block {
    Air = 0,
    Stone = 1,
    Dirt = 2,
    GrassBlock = 3,
    Sand = 4,
    Gravel = 5,
    Water = 6,
    Bedrock = 7,
    OakLog = 8,
    OakLeaves = 9,
    BirchLog = 10,
    BirchLeaves = 11,
    SpruceLog = 12,
    SpruceLeaves = 13,
    SnowBlock = 14,
    Sandstone = 15,
    Cobblestone = 16,
    OakPlanks = 17,
    Glass = 18,
}

impl Block {
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => Block::Air,
            1 => Block::Stone,
            2 => Block::Dirt,
            3 => Block::GrassBlock,
            4 => Block::Sand,
            5 => Block::Gravel,
            6 => Block::Water,
            7 => Block::Bedrock,
            8 => Block::OakLog,
            9 => Block::OakLeaves,
            10 => Block::BirchLog,
            11 => Block::BirchLeaves,
            12 => Block::SpruceLog,
            13 => Block::SpruceLeaves,
            14 => Block::SnowBlock,
            15 => Block::Sandstone,
            16 => Block::Cobblestone,
            17 => Block::OakPlanks,
            18 => Block::Glass,
            _ => Block::Air,
        }
    }

    pub fn is_air(self) -> bool {
        matches!(self, Block::Air)
    }

    pub fn is_water(self) -> bool {
        matches!(self, Block::Water)
    }

    pub fn is_leaves(self) -> bool {
        matches!(
            self,
            Block::OakLeaves | Block::BirchLeaves | Block::SpruceLeaves
        )
    }

    pub fn is_log(self) -> bool {
        matches!(self, Block::OakLog | Block::BirchLog | Block::SpruceLog)
    }

    /// Solid, opaque terrain block (water and leaves are not opaque).
    pub fn is_sky_opaque(self) -> bool {
        !self.is_air() && !self.is_water() && !self.is_leaves()
    }

    /// Blocks that block motion / count for the MOTION_BLOCKING heightmaps.
    pub fn is_motion_blocking(self) -> bool {
        !self.is_air()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Biome {
    Plains,
    Forest,
    Taiga,
    SnowyPlains,
    Desert,
    Beach,
    Ocean,
    WindsweptHills,
}

impl Biome {
    pub fn registry_name(self) -> &'static str {
        match self {
            Biome::Plains => "plains",
            Biome::Forest => "forest",
            Biome::Taiga => "taiga",
            Biome::SnowyPlains => "snowy_plains",
            Biome::Desert => "desert",
            Biome::Beach => "beach",
            Biome::Ocean => "ocean",
            Biome::WindsweptHills => "windswept_hills",
        }
    }

    pub fn is_tree_biome(self) -> bool {
        matches!(self, Biome::Plains | Biome::Forest | Biome::Taiga)
    }
}

/// Canonical generated chunk column. Sections are stored bottom-to-top, each
/// 4096 blocks indexed by `x + z * 16 + y * 256` (y relative to section).
#[derive(Clone)]
pub struct ChunkColumn {
    pub cx: i32,
    pub cz: i32,
    pub biome: Biome,
    sections: Box<[[u8; 4096]; SECTION_COUNT]>,
}

impl ChunkColumn {
    pub fn new(cx: i32, cz: i32, biome: Biome) -> Self {
        Self {
            cx,
            cz,
            biome,
            sections: Box::new([[0u8; 4096]; SECTION_COUNT]),
        }
    }

    #[inline]
    fn section_index(x: usize, y: i32, z: usize) -> Option<(usize, usize)> {
        let rel = y - WORLD_MIN_Y;
        if !(0..WORLD_HEIGHT).contains(&rel) || x >= 16 || z >= 16 {
            return None;
        }
        let section = (rel as usize) / 16;
        let ry = (rel as usize) % 16;
        Some((section, x + z * 16 + ry * 256))
    }

    #[inline]
    pub fn set_local(&mut self, x: usize, y: i32, z: usize, block: Block) {
        if let Some((section, index)) = Self::section_index(x, y, z) {
            self.sections[section][index] = block as u8;
        }
    }

    #[inline]
    pub fn get_local(&self, x: usize, y: i32, z: usize) -> Block {
        match Self::section_index(x, y, z) {
            Some((section, index)) => Block::from_u8(self.sections[section][index]),
            None => Block::Air,
        }
    }

    pub fn section(&self, index: usize) -> &[u8; 4096] {
        &self.sections[index]
    }

    /// Highest Y in column (local x,z) matching predicate, if any.
    pub fn highest_in_column<F: Fn(Block) -> bool>(
        &self,
        x: usize,
        z: usize,
        pred: F,
    ) -> Option<i32> {
        for section in (0..SECTION_COUNT).rev() {
            let blocks = &self.sections[section];
            let base = WORLD_MIN_Y + (section as i32) * 16;
            for ry in (0..16).rev() {
                let block = Block::from_u8(blocks[x + z * 16 + ry * 256]);
                if pred(block) {
                    return Some(base + ry as i32);
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SpawnPoint {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

pub struct WorldGen {
    seed: i64,
}

impl WorldGen {
    pub fn new(seed: i64) -> Self {
        Self { seed }
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// Terrain surface height (Y of the topmost terrain block, may be below
    /// sea level). Water is not included.
    pub fn terrain_height(&self, x: i32, z: i32) -> i32 {
        let seed = self.seed as u64;
        let xf = x as f32;
        let zf = z as f32;

        let continent = fbm2(
            seed ^ 0x1111_2222_3333_4444,
            xf * 0.0016,
            zf * 0.0016,
            4,
            2.0,
            0.5,
        );
        let detail = fbm2(
            seed ^ 0x5555_6666_7777_8888,
            xf * 0.013,
            zf * 0.013,
            4,
            2.0,
            0.5,
        );
        let ridge_raw = fbm2(
            seed ^ 0x9999_aaaa_bbbb_cccc,
            xf * 0.0045,
            zf * 0.0045,
            3,
            2.0,
            0.55,
        );
        let ridge = 1.0 - ridge_raw.abs();
        let mount = smoothstep(0.05, 0.45, continent * 1.6 + ridge_raw * 0.3);
        let base = 72.0 + continent * 70.0 + detail * 8.0;
        let mountains = mount * mount * (ridge * 70.0 + ridge_raw.max(0.0) * 30.0 + detail * 12.0);
        (base + mountains).round().clamp(-60.0, 240.0) as i32
    }

    pub fn biome_at(&self, x: i32, z: i32) -> Biome {
        let height = self.terrain_height(x, z);
        self.biome_for_height(x, z, height)
    }

    fn biome_for_height(&self, x: i32, z: i32, height: i32) -> Biome {
        if height < 60 {
            return Biome::Ocean;
        }
        if height <= 64 {
            return Biome::Beach;
        }
        if height > 108 {
            return Biome::WindsweptHills;
        }
        let seed = self.seed as u64;
        let xf = x as f32;
        let zf = z as f32;
        let temperature = fbm2(
            seed ^ 0xdddd_eeee_ffff_0001,
            xf * 0.0018,
            zf * 0.0018,
            3,
            2.0,
            0.5,
        );
        let humidity = fbm2(
            seed ^ 0x2222_3333_4444_5556,
            xf * 0.0022,
            zf * 0.0022,
            3,
            2.0,
            0.5,
        );
        if temperature < -0.10 {
            if humidity > 0.0 {
                Biome::Taiga
            } else {
                Biome::SnowyPlains
            }
        } else if temperature > 0.10 && humidity < 0.0 {
            Biome::Desert
        } else if humidity > 0.05 {
            Biome::Forest
        } else {
            Biome::Plains
        }
    }

    /// Find a dry land spawn close to the origin (searching in a spiral).
    pub fn spawn_point(&self) -> SpawnPoint {
        for radius in 0..=160i32 {
            // Only check the ring at this radius (step 2 blocks).
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    if radius > 0 && dx.abs() != radius && dz.abs() != radius {
                        continue;
                    }
                    let x = dx * 2;
                    let z = dz * 2;
                    let height = self.terrain_height(x, z);
                    let biome = self.biome_for_height(x, z, height);
                    if (SEA_LEVEL..=100).contains(&height) && biome != Biome::Ocean {
                        return SpawnPoint {
                            x: f64::from(x) + 0.5,
                            y: f64::from(height + 1),
                            z: f64::from(z) + 0.5,
                            yaw: 0.0,
                            pitch: 0.0,
                        };
                    }
                }
            }
        }
        let height = self.terrain_height(0, 0);
        SpawnPoint {
            x: 0.5,
            y: f64::from(height + 1),
            z: 0.5,
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    pub fn generate_chunk(&self, cx: i32, cz: i32) -> ChunkColumn {
        let biome = self.biome_at(cx * 16 + 8, cz * 16 + 8);
        let mut column = ChunkColumn::new(cx, cz, biome);

        for z in 0..16usize {
            for x in 0..16usize {
                let wx = cx * 16 + x as i32;
                let wz = cz * 16 + z as i32;
                let height = self.terrain_height(wx, wz);
                let local_biome = self.biome_for_height(wx, wz, height);

                column.set_local(x, WORLD_MIN_Y, z, Block::Bedrock);
                for y in (WORLD_MIN_Y + 1)..=height {
                    column.set_local(x, y, z, Block::Stone);
                }

                let (top, filler, depth) = match local_biome {
                    Biome::Ocean => {
                        if height > 45 {
                            (Block::Sand, Block::Sand, 3)
                        } else {
                            (Block::Gravel, Block::Gravel, 3)
                        }
                    }
                    Biome::Beach => (Block::Sand, Block::Sand, 4),
                    Biome::Desert => (Block::Sand, Block::Sand, 4),
                    Biome::WindsweptHills => {
                        if height > 120 {
                            (Block::SnowBlock, Block::Stone, 1)
                        } else if height > 96 {
                            (Block::Stone, Block::Stone, 1)
                        } else {
                            (Block::GrassBlock, Block::Dirt, 3)
                        }
                    }
                    Biome::SnowyPlains => (Block::SnowBlock, Block::Dirt, 3),
                    Biome::Taiga | Biome::Forest | Biome::Plains => {
                        if height > 100 {
                            (Block::Stone, Block::Stone, 1)
                        } else {
                            (Block::GrassBlock, Block::Dirt, 3)
                        }
                    }
                };

                for d in 0..depth {
                    let y = height - d;
                    if y > WORLD_MIN_Y {
                        column.set_local(x, y, z, if d == 0 { top } else { filler });
                    }
                }
                if local_biome == Biome::Desert {
                    for d in 4..8 {
                        let y = height - d;
                        if y > WORLD_MIN_Y {
                            column.set_local(x, y, z, Block::Sandstone);
                        }
                    }
                }

                if height < SEA_LEVEL {
                    for y in (height + 1)..SEA_LEVEL {
                        column.set_local(x, y, z, Block::Water);
                    }
                }
            }
        }

        // Trees may cross chunk borders: apply candidates from the 3x3
        // neighborhood of chunks using the same deterministic placement.
        for dz in -1..=1 {
            for dx in -1..=1 {
                for tree in self.chunk_trees(cx + dx, cz + dz) {
                    apply_tree(&mut column, &tree);
                }
            }
        }

        column
    }

    fn chunk_trees(&self, cx: i32, cz: i32) -> Vec<Tree> {
        let center_biome = self.biome_at(cx * 16 + 8, cz * 16 + 8);
        let count = match center_biome {
            Biome::Forest => 7,
            Biome::Taiga => 5,
            Biome::Plains => 1,
            _ => 0,
        };
        let mut trees = Vec::new();
        for index in 0..count {
            let h = tree_hash(self.seed as u64, cx, cz, index);
            let lx = (h & 0xF) as i32;
            let lz = ((h >> 8) & 0xF) as i32;
            let wx = cx * 16 + lx;
            let wz = cz * 16 + lz;
            let height = self.terrain_height(wx, wz);
            if !(SEA_LEVEL..=104).contains(&height) {
                continue;
            }
            let local_biome = self.biome_for_height(wx, wz, height);
            let kind = match local_biome {
                Biome::Forest => {
                    if (h >> 16) & 3 == 0 {
                        TreeKind::Birch
                    } else {
                        TreeKind::Oak
                    }
                }
                Biome::Taiga => TreeKind::Spruce,
                Biome::Plains => TreeKind::Oak,
                _ => continue,
            };
            let trunk = 4 + (((h >> 20) & 3) as i32);
            trees.push(Tree {
                x: wx,
                z: wz,
                base_y: height + 1,
                trunk,
                kind,
            });
        }
        trees
    }
}

#[derive(Debug, Clone, Copy)]
enum TreeKind {
    Oak,
    Birch,
    Spruce,
}

#[derive(Debug, Clone, Copy)]
struct Tree {
    x: i32,
    z: i32,
    base_y: i32,
    trunk: i32,
    kind: TreeKind,
}

fn apply_tree(column: &mut ChunkColumn, tree: &Tree) {
    let min_x = column.cx * 16;
    let min_z = column.cz * 16;
    let (log, leaves) = match tree.kind {
        TreeKind::Oak => (Block::OakLog, Block::OakLeaves),
        TreeKind::Birch => (Block::BirchLog, Block::BirchLeaves),
        TreeKind::Spruce => (Block::SpruceLog, Block::SpruceLeaves),
    };
    let top_y = tree.base_y + tree.trunk - 1;
    let leaf_radius = if matches!(tree.kind, TreeKind::Spruce) {
        1
    } else {
        2
    };

    // Leaves first (do not overwrite terrain or logs).
    for ly in (top_y - 2)..=(top_y + 1) {
        let r: i32 = if ly >= top_y { 1 } else { leaf_radius };
        for dz in -r..=r {
            for dx in -r..=r {
                if dx.abs() == r
                    && dz.abs() == r
                    && (ly == top_y + 1 || (dx * dx + dz * dz) > r * r + 1)
                {
                    continue;
                }
                let wx = tree.x + dx;
                let wz = tree.z + dz;
                let lx = wx - min_x;
                let lz = wz - min_z;
                if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
                    continue;
                }
                let (lx, lz) = (lx as usize, lz as usize);
                if column.get_local(lx, ly, lz).is_air() {
                    column.set_local(lx, ly, lz, leaves);
                }
            }
        }
    }
    // Trunk (overwrite air/leaves; never replace terrain blocks such as
    // water or stone, but the base is the surface block top so air above).
    for y in tree.base_y..=top_y {
        let lx = tree.x - min_x;
        let lz = tree.z - min_z;
        if (0..16).contains(&lx) && (0..16).contains(&lz) {
            let (lx, lz) = (lx as usize, lz as usize);
            let existing = column.get_local(lx, y, lz);
            if existing.is_air() || existing.is_leaves() {
                column.set_local(lx, y, lz, log);
            }
        }
    }
}

#[inline]
fn tree_hash(seed: u64, cx: i32, cz: i32, index: u32) -> u64 {
    let mut h = seed
        ^ (cx as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (cz as i64 as u64)
            .wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            .rotate_left(17)
        ^ u64::from(index).wrapping_mul(0x1656_67B1_9E37_79F9);
    splitmix64(&mut h)
}

#[inline]
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn hash2(seed: u64, x: i32, z: i32) -> u64 {
    let mut h = seed
        ^ (x as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (z as i64 as u64)
            .wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            .rotate_left(31);
    splitmix64(&mut h)
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn grad2(hash: u64, dx: f32, dz: f32) -> f32 {
    match hash & 7 {
        0 => dx + dz,
        1 => -dx + dz,
        2 => dx - dz,
        3 => -dx - dz,
        4 => dx,
        5 => -dx,
        6 => dz,
        _ => -dz,
    }
}

/// 2D gradient (Perlin-style) noise, roughly in [-1, 1].
fn perlin2(seed: u64, x: f32, z: f32) -> f32 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let xf = x - xi as f32;
    let zf = z - zi as f32;
    let u = fade(xf);
    let v = fade(zf);
    let n00 = grad2(hash2(seed, xi, zi), xf, zf);
    let n10 = grad2(hash2(seed, xi + 1, zi), xf - 1.0, zf);
    let n01 = grad2(hash2(seed, xi, zi + 1), xf, zf - 1.0);
    let n11 = grad2(hash2(seed, xi + 1, zi + 1), xf - 1.0, zf - 1.0);
    let value = lerp(lerp(n00, n10, u), lerp(n01, n11, u), v);
    // Normalize the 8-direction gradient range to about [-1, 1].
    (value * 0.707).clamp(-1.0, 1.0)
}

fn fbm2(seed: u64, mut x: f32, mut z: f32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let mut sum = 0.0f32;
    let mut amplitude = 1.0f32;
    let mut norm = 0.0f32;
    for octave in 0..octaves {
        let octave_seed = seed.wrapping_add(u64::from(octave).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        sum += perlin2(octave_seed, x, z) * amplitude;
        norm += amplitude;
        amplitude *= gain;
        x *= lacunarity;
        z *= lacunarity;
    }
    sum / norm
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_deterministic_and_bounded() {
        let a = WorldGen::new(12345);
        let b = WorldGen::new(12345);
        for (x, z) in [(0, 0), (123, -456), (-9999, 4321)] {
            assert_eq!(a.terrain_height(x, z), b.terrain_height(x, z));
            assert_eq!(a.biome_at(x, z), b.biome_at(x, z));
        }
        let c = WorldGen::new(54321);
        let mut differs = false;
        for x in (0..2000).step_by(37) {
            if a.terrain_height(x, 0) != c.terrain_height(x, 0) {
                differs = true;
                break;
            }
        }
        assert!(differs, "seed must affect terrain");
    }

    #[test]
    fn heights_stay_in_range() {
        let gen = WorldGen::new(42);
        let mut min = i32::MAX;
        let mut max = i32::MIN;
        for x in (-2048..2048).step_by(64) {
            for z in (-2048..2048).step_by(64) {
                let h = gen.terrain_height(x, z);
                assert!((-60..=240).contains(&h));
                min = min.min(h);
                max = max.max(h);
            }
        }
        assert!(max > SEA_LEVEL + 10, "expected terrain above sea level");
        assert!(min < SEA_LEVEL - 10, "expected terrain below sea level");
    }

    #[test]
    fn spawn_is_dry_land() {
        for seed in [0, 1, 42, 987654321] {
            let gen = WorldGen::new(seed);
            let spawn = gen.spawn_point();
            let x = spawn.x.floor() as i32;
            let z = spawn.z.floor() as i32;
            let h = gen.terrain_height(x, z);
            assert_eq!(spawn.y, f64::from(h + 1));
            assert!(h >= SEA_LEVEL);
            assert!(gen.biome_at(x, z) != Biome::Ocean);
        }
    }

    #[test]
    fn generated_chunk_has_expected_layers() {
        let gen = WorldGen::new(7);
        let column = gen.generate_chunk(0, 0);
        assert_eq!(column.cx, 0);
        assert_eq!(column.cz, 0);
        let mut saw_ground = false;
        for x in 0..16 {
            for z in 0..16 {
                let top = column
                    .highest_in_column(x, z, |b| b.is_motion_blocking())
                    .unwrap();
                // Bedrock floor always present.
                assert_eq!(column.get_local(x, WORLD_MIN_Y, z), Block::Bedrock);
                let top_block = column.get_local(x, top, z);
                // Highest non-air block is never above 241.
                assert!(top <= 242);
                if top_block == Block::Water {
                    // Water columns are filled up to sea level - 1.
                    assert_eq!(top, SEA_LEVEL - 1);
                    assert_eq!(column.get_local(x, SEA_LEVEL - 1, z), Block::Water);
                } else {
                    saw_ground = true;
                    assert!(top >= SEA_LEVEL || top_block.is_log() || top_block.is_leaves());
                }
            }
        }
        assert!(saw_ground);
    }

    #[test]
    fn ocean_columns_are_flooded_to_sea_level() {
        let gen = WorldGen::new(7);
        let mut found = false;
        'outer: for cx in -40..40 {
            for cz in -40..40 {
                if gen.biome_at(cx * 16 + 8, cz * 16 + 8) == Biome::Ocean {
                    let column = gen.generate_chunk(cx, cz);
                    for x in 0..16 {
                        for z in 0..16 {
                            let wx = cx * 16 + x as i32;
                            let wz = cz * 16 + z as i32;
                            let h = gen.terrain_height(wx, wz);
                            if h < SEA_LEVEL - 1 {
                                let top = column.get_local(x, h, z);
                                assert!(
                                    top.is_sky_opaque()
                                        || top == Block::Gravel
                                        || top == Block::Sand
                                );
                                for y in (h + 1)..SEA_LEVEL {
                                    assert_eq!(column.get_local(x, y, z), Block::Water);
                                }
                                assert_eq!(column.get_local(x, SEA_LEVEL, z), Block::Air);
                                found = true;
                                break 'outer;
                            }
                        }
                    }
                }
            }
        }
        assert!(found, "no ocean water columns found");
    }

    #[test]
    fn trees_are_consistent_across_chunk_borders() {
        let gen = WorldGen::new(7);
        // Find a forest chunk with trees.
        let mut forest = None;
        'outer: for cx in -64..64 {
            for cz in -64..64 {
                if gen.biome_at(cx * 16 + 8, cz * 16 + 8) == Biome::Forest {
                    forest = Some((cx, cz));
                    break 'outer;
                }
            }
        }
        let (cx, cz) = forest.expect("forest biome");
        let a = gen.generate_chunk(cx, cz);
        let b = gen.generate_chunk(cx, cz);
        for section in 0..SECTION_COUNT {
            assert_eq!(a.section(section), b.section(section));
        }
        // Trees near the east border must also be applied when generating the
        // neighbouring chunk (canopy crossing the chunk boundary).
        let east = gen.generate_chunk(cx + 1, cz);
        let trees = gen.chunk_trees(cx, cz);
        let mut crossing = 0;
        for tree in &trees {
            let lx = tree.x - cx * 16;
            if lx < 14 {
                continue;
            }
            let lz = (tree.z - cz * 16) as usize;
            let top_y = tree.base_y + tree.trunk - 1;
            let mut found = false;
            for x in 0..2usize {
                for y in (top_y - 2)..=(top_y + 1) {
                    for z in lz.saturating_sub(2)..=(lz + 2).min(15) {
                        let block = east.get_local(x, y, z);
                        if block.is_leaves() || block.is_log() {
                            found = true;
                        }
                    }
                }
            }
            assert!(
                found,
                "tree crossing east border missing from neighbour chunk"
            );
            crossing += 1;
        }
        let _ = crossing;
        // Check that some tree logs exist somewhere near the forest chunk.
        let mut saw_logs = false;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let c = gen.generate_chunk(cx + dx, cz + dz);
                for x in 0..16 {
                    for z in 0..16 {
                        if c.highest_in_column(x, z, |b| b.is_log()).is_some() {
                            saw_logs = true;
                        }
                    }
                }
            }
        }
        assert!(saw_logs, "expected tree logs in forest area");
    }
}
