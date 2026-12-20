//! Java chunk encoding on top of the canonical `mc-world` generator, with a
//! bounded cache of encoded chunk packets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mc_proto_java::codec::Writer;
use mc_proto_java::play::{encode_level_chunk_with_light, LightData};
use mc_proto_java::vanilla_data::{
    BIOME_BEACH, BIOME_DESERT, BIOME_FOREST, BIOME_OCEAN, BIOME_PLAINS, BIOME_SNOWY_PLAINS,
    BIOME_TAIGA, BIOME_WINDSWEPT_HILLS, BLOCK_STATE_AIR, BLOCK_STATE_BEDROCK,
    BLOCK_STATE_BIRCH_LEAVES, BLOCK_STATE_BIRCH_LOG, BLOCK_STATE_COBBLESTONE, BLOCK_STATE_DIRT,
    BLOCK_STATE_GLASS, BLOCK_STATE_GRASS_BLOCK, BLOCK_STATE_GRAVEL, BLOCK_STATE_OAK_LEAVES,
    BLOCK_STATE_OAK_LOG, BLOCK_STATE_OAK_PLANKS, BLOCK_STATE_SAND, BLOCK_STATE_SANDSTONE,
    BLOCK_STATE_SNOW_BLOCK, BLOCK_STATE_SPRUCE_LEAVES, BLOCK_STATE_SPRUCE_LOG, BLOCK_STATE_STONE,
    BLOCK_STATE_WATER, ITEM_BIRCH_LEAVES, ITEM_BIRCH_LOG, ITEM_COBBLESTONE, ITEM_DIRT, ITEM_GLASS,
    ITEM_GRASS_BLOCK, ITEM_GRAVEL, ITEM_OAK_LEAVES, ITEM_OAK_LOG, ITEM_OAK_PLANKS, ITEM_SAND,
    ITEM_SANDSTONE, ITEM_SNOW_BLOCK, ITEM_SPRUCE_LEAVES, ITEM_SPRUCE_LOG, ITEM_STONE,
};

/// Item dropped when a block is broken, if any.
pub fn block_drop_item(block: Block) -> Option<i32> {
    match block {
        Block::Air | Block::Water | Block::Bedrock => None,
        Block::Stone => Some(ITEM_COBBLESTONE),
        Block::GrassBlock => Some(ITEM_DIRT),
        Block::Dirt => Some(ITEM_DIRT),
        Block::Sand => Some(ITEM_SAND),
        Block::Gravel => Some(ITEM_GRAVEL),
        Block::OakLog => Some(ITEM_OAK_LOG),
        Block::OakLeaves => Some(ITEM_OAK_LEAVES),
        Block::BirchLog => Some(ITEM_BIRCH_LOG),
        Block::BirchLeaves => Some(ITEM_BIRCH_LEAVES),
        Block::SpruceLog => Some(ITEM_SPRUCE_LOG),
        Block::SpruceLeaves => Some(ITEM_SPRUCE_LEAVES),
        Block::SnowBlock => Some(ITEM_SNOW_BLOCK),
        Block::Sandstone => Some(ITEM_SANDSTONE),
        Block::Cobblestone => Some(ITEM_COBBLESTONE),
        Block::OakPlanks => Some(ITEM_OAK_PLANKS),
        Block::Glass => Some(ITEM_GLASS),
    }
}

/// Block placed when using an item from the hotbar/offhand, if placeable.
pub fn placeable_block_for_item(item_id: i32) -> Option<Block> {
    match item_id {
        ITEM_STONE => Some(Block::Stone),
        ITEM_DIRT => Some(Block::Dirt),
        ITEM_GRASS_BLOCK => Some(Block::GrassBlock),
        ITEM_COBBLESTONE => Some(Block::Cobblestone),
        ITEM_SAND => Some(Block::Sand),
        ITEM_GRAVEL => Some(Block::Gravel),
        ITEM_OAK_LOG => Some(Block::OakLog),
        ITEM_OAK_LEAVES => Some(Block::OakLeaves),
        ITEM_BIRCH_LOG => Some(Block::BirchLog),
        ITEM_BIRCH_LEAVES => Some(Block::BirchLeaves),
        ITEM_SPRUCE_LOG => Some(Block::SpruceLog),
        ITEM_SPRUCE_LEAVES => Some(Block::SpruceLeaves),
        ITEM_SNOW_BLOCK => Some(Block::SnowBlock),
        ITEM_SANDSTONE => Some(Block::Sandstone),
        ITEM_OAK_PLANKS => Some(Block::OakPlanks),
        ITEM_GLASS => Some(Block::Glass),
        _ => None,
    }
}
use mc_world::{
    Biome, Block, ChunkColumn, SpawnPoint, WorldGen, SECTION_COUNT, WORLD_HEIGHT, WORLD_MIN_Y,
};

const CHUNK_CACHE_LIMIT: usize = 2048;
const COLUMN_CACHE_LIMIT: usize = 512;

/// Java 26.3 global block state ID for a canonical block.
pub fn java_block_state_id(block: Block) -> i32 {
    match block {
        Block::Air => BLOCK_STATE_AIR,
        Block::Stone => BLOCK_STATE_STONE,
        Block::Dirt => BLOCK_STATE_DIRT,
        Block::GrassBlock => BLOCK_STATE_GRASS_BLOCK,
        Block::Sand => BLOCK_STATE_SAND,
        Block::Gravel => BLOCK_STATE_GRAVEL,
        Block::Water => BLOCK_STATE_WATER,
        Block::Bedrock => BLOCK_STATE_BEDROCK,
        Block::OakLog => BLOCK_STATE_OAK_LOG,
        Block::OakLeaves => BLOCK_STATE_OAK_LEAVES,
        Block::BirchLog => BLOCK_STATE_BIRCH_LOG,
        Block::BirchLeaves => BLOCK_STATE_BIRCH_LEAVES,
        Block::SpruceLog => BLOCK_STATE_SPRUCE_LOG,
        Block::SpruceLeaves => BLOCK_STATE_SPRUCE_LEAVES,
        Block::SnowBlock => BLOCK_STATE_SNOW_BLOCK,
        Block::Sandstone => BLOCK_STATE_SANDSTONE,
        Block::Cobblestone => BLOCK_STATE_COBBLESTONE,
        Block::OakPlanks => BLOCK_STATE_OAK_PLANKS,
        Block::Glass => BLOCK_STATE_GLASS,
    }
}

fn java_biome_id(biome: Biome) -> i32 {
    match biome {
        Biome::Plains => BIOME_PLAINS,
        Biome::Forest => BIOME_FOREST,
        Biome::Taiga => BIOME_TAIGA,
        Biome::SnowyPlains => BIOME_SNOWY_PLAINS,
        Biome::Desert => BIOME_DESERT,
        Biome::Beach => BIOME_BEACH,
        Biome::Ocean => BIOME_OCEAN,
        Biome::WindsweptHills => BIOME_WINDSWEPT_HILLS,
    }
}

type ChunkPacketCache = HashMap<(i32, i32), Arc<Vec<u8>>>;
type ColumnCache = HashMap<(i32, i32), Arc<ChunkColumn>>;
type ChunkOverrides = HashMap<(i32, i32), HashMap<(i32, i32, i32), Block>>;

pub struct World {
    gen: WorldGen,
    spawn: SpawnPoint,
    java_cache: Mutex<ChunkPacketCache>,
    column_cache: Mutex<ColumnCache>,
    overrides: Mutex<ChunkOverrides>,
}

impl World {
    pub fn new(seed: i64) -> Self {
        let gen = WorldGen::new(seed);
        let spawn = gen.spawn_point();
        Self {
            gen,
            spawn,
            java_cache: Mutex::new(HashMap::new()),
            column_cache: Mutex::new(HashMap::new()),
            overrides: Mutex::new(HashMap::new()),
        }
    }

    /// Base generated column without block overrides, cached for physics and
    /// AI block queries.
    fn base_column(&self, cx: i32, cz: i32) -> Arc<ChunkColumn> {
        if let Some(column) = self
            .column_cache
            .lock()
            .expect("column cache poisoned")
            .get(&(cx, cz))
            .cloned()
        {
            return column;
        }
        let column = Arc::new(self.gen.generate_chunk(cx, cz));
        let mut cache = self.column_cache.lock().expect("column cache poisoned");
        if cache.len() >= COLUMN_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert((cx, cz), Arc::clone(&column));
        column
    }

    /// Current block at world coordinates, including player modifications.
    pub fn block_at(&self, wx: i32, y: i32, wz: i32) -> Block {
        if !(WORLD_MIN_Y..WORLD_MIN_Y + WORLD_HEIGHT).contains(&y) {
            return Block::Air;
        }
        let cx = wx.div_euclid(16);
        let cz = wz.div_euclid(16);
        if let Some(block) = self
            .overrides
            .lock()
            .expect("overrides poisoned")
            .get(&(cx, cz))
            .and_then(|map| map.get(&(wx, y, wz)))
        {
            return *block;
        }
        let lx = wx.rem_euclid(16) as usize;
        let lz = wz.rem_euclid(16) as usize;
        self.base_column(cx, cz).get_local(lx, y, lz)
    }

    /// Set a block override and invalidate the encoded chunk cache.
    pub fn set_block(&self, wx: i32, y: i32, wz: i32, block: Block) {
        if !(WORLD_MIN_Y..WORLD_MIN_Y + WORLD_HEIGHT).contains(&y) {
            return;
        }
        let cx = wx.div_euclid(16);
        let cz = wz.div_euclid(16);
        self.overrides
            .lock()
            .expect("overrides poisoned")
            .entry((cx, cz))
            .or_default()
            .insert((wx, y, wz), block);
        self.java_cache
            .lock()
            .expect("chunk cache poisoned")
            .remove(&(cx, cz));
    }

    pub fn seed(&self) -> i64 {
        self.gen.seed()
    }

    pub fn spawn(&self) -> SpawnPoint {
        self.spawn
    }

    pub fn generator(&self) -> &WorldGen {
        &self.gen
    }

    /// Encode (or fetch from cache) the `Level Chunk With Light` packet body
    /// for Java 26.3.
    pub fn java_chunk(&self, cx: i32, cz: i32) -> Arc<Vec<u8>> {
        if let Some(packet) = self
            .java_cache
            .lock()
            .expect("chunk cache poisoned")
            .get(&(cx, cz))
            .cloned()
        {
            return packet;
        }
        let mut column = (*self.base_column(cx, cz)).clone();
        if let Some(chunk_overrides) = self
            .overrides
            .lock()
            .expect("overrides poisoned")
            .get(&(cx, cz))
            .cloned()
        {
            for ((wx, y, wz), block) in chunk_overrides {
                column.set_local(
                    wx.rem_euclid(16) as usize,
                    y,
                    wz.rem_euclid(16) as usize,
                    block,
                );
            }
        }
        let packet = Arc::new(encode_java_chunk(&column));
        let mut cache = self.java_cache.lock().expect("chunk cache poisoned");
        if cache.len() >= CHUNK_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert((cx, cz), Arc::clone(&packet));
        packet
    }
}

/// Build a Java 26.3 chunk packet body from a canonical chunk column.
pub fn encode_java_chunk(column: &ChunkColumn) -> Vec<u8> {
    let mut data = Writer::with_capacity(8192);
    for section in 0..SECTION_COUNT {
        let blocks = column.section(section);
        let mut states = [0u16; 4096];
        let mut block_count = 0i16;
        let mut fluid_count = 0i16;
        for (slot, raw) in blocks.iter().enumerate() {
            let block = Block::from_u8(*raw);
            if !block.is_air() {
                block_count += 1;
            }
            if block.is_water() {
                fluid_count += 1;
            }
            states[slot] = java_block_state_id(block) as u16;
        }
        data.write_i16(block_count);
        data.write_i16(fluid_count);
        encode_block_states(&mut data, &states);
        // Single-valued biome container.
        data.write_u8(0);
        data.write_varint(java_biome_id(column.biome));
    }

    let heightmaps = compute_heightmaps(column);
    let light = compute_light(column);
    let sky_arrays: Vec<&[u8]> = light.sky_arrays.iter().map(Vec::as_slice).collect();
    let empty_block_mask = [0xffu8, 0xff, 0xff, 0x03];
    let light_data = LightData {
        sky_mask: &light.sky_mask,
        block_mask: &[],
        empty_sky_mask: &light.empty_sky_mask,
        empty_block_mask: &empty_block_mask,
        sky_arrays: &sky_arrays,
        block_arrays: &[],
    };
    let heightmap_entries = [
        (1, heightmaps.world_surface.as_slice()),
        (5, heightmaps.motion_no_leaves.as_slice()),
        (4, heightmaps.motion_blocking.as_slice()),
    ];
    encode_level_chunk_with_light(
        column.cx,
        column.cz,
        &heightmap_entries,
        data.as_slice(),
        &light_data,
    )
}

fn encode_block_states(w: &mut Writer, states: &[u16]) {
    let mut palette: Vec<u16> = Vec::new();
    let mut too_large = false;
    for &state in states {
        if !palette.contains(&state) {
            palette.push(state);
            if palette.len() > 256 {
                too_large = true;
                break;
            }
        }
    }
    if palette.len() <= 1 && !too_large {
        w.write_u8(0);
        w.write_varint(i32::from(*palette.first().unwrap_or(&0)));
        return;
    }

    if too_large {
        // Direct palette: vanilla uses 15 bits per entry.
        const BPE: u8 = 15;
        const PER_LONG: usize = 64 / BPE as usize; // 4
        let longs = 4096usize.div_ceil(PER_LONG);
        w.write_u8(BPE);
        for long_index in 0..longs {
            let mut value = 0u64;
            for slot in 0..PER_LONG {
                let index = long_index * PER_LONG + slot;
                if index >= 4096 {
                    break;
                }
                value |= u64::from(states[index]) << (slot * BPE as usize);
            }
            w.write_i64(value as i64);
        }
        return;
    }

    let count = palette.len();
    let bits = (usize::BITS - (count - 1).leading_zeros()).max(4) as u8;
    let bpe = bits;
    let per_long = 64 / bpe as usize;
    let longs = 4096usize.div_ceil(per_long);
    let mask = (1u64 << bpe) - 1;
    w.write_u8(bpe);
    w.write_varint(palette.len() as i32);
    for &state in &palette {
        w.write_varint(i32::from(state));
    }
    for long_index in 0..longs {
        let mut value = 0u64;
        for slot in 0..per_long {
            let index = long_index * per_long + slot;
            if index >= 4096 {
                break;
            }
            let palette_index = palette
                .iter()
                .position(|&s| s == states[index])
                .expect("state in palette") as u64;
            value |= (palette_index & mask) << (slot * bpe as usize);
        }
        w.write_i64(value as i64);
    }
}

struct Heightmaps {
    world_surface: Vec<i64>,
    motion_blocking: Vec<i64>,
    motion_no_leaves: Vec<i64>,
}

fn compute_heightmaps(column: &ChunkColumn) -> Heightmaps {
    let mut surface_values = [0u16; 256];
    let mut motion_values = [0u16; 256];
    let mut no_leaves_values = [0u16; 256];
    for z in 0..16usize {
        for x in 0..16usize {
            let index = x + z * 16;
            let encode = |y: Option<i32>| -> u16 {
                match y {
                    Some(y) => (y - WORLD_MIN_Y + 1).clamp(0, WORLD_HEIGHT) as u16,
                    None => 0,
                }
            };
            surface_values[index] = encode(column.highest_in_column(x, z, |b| !b.is_air()));
            motion_values[index] =
                encode(column.highest_in_column(x, z, |b| b.is_motion_blocking()));
            no_leaves_values[index] = encode(
                column.highest_in_column(x, z, |b| b.is_motion_blocking() && !b.is_leaves()),
            );
        }
    }
    Heightmaps {
        world_surface: pack_heightmap(&surface_values),
        motion_blocking: pack_heightmap(&motion_values),
        motion_no_leaves: pack_heightmap(&no_leaves_values),
    }
}

/// Heightmap packing: 9 bits per entry, 256 columns, 7 entries per long,
/// 37 longs total.
fn pack_heightmap(values: &[u16; 256]) -> Vec<i64> {
    const BITS: u32 = 9;
    const PER_LONG: usize = 7;
    let mut longs = vec![0u64; 256usize.div_ceil(PER_LONG)];
    for (index, &value) in values.iter().enumerate() {
        let long = index / PER_LONG;
        let shift = (index % PER_LONG) as u32 * BITS;
        longs[long] |= u64::from(value & 0x1ff) << shift;
    }
    longs.into_iter().map(|v| v as i64).collect()
}

struct LightComputation {
    sky_mask: Vec<u8>,
    empty_sky_mask: Vec<u8>,
    sky_arrays: Vec<Vec<u8>>,
}

fn mask_bytes(bits: &[bool; 26]) -> Vec<u8> {
    let mut bytes = [0u8; 4];
    for (index, &set) in bits.iter().enumerate() {
        if set {
            bytes[index / 8] |= 1 << (index % 8);
        }
    }
    let mut len = 4;
    while len > 0 && bytes[len - 1] == 0 {
        len -= 1;
    }
    bytes[..len].to_vec()
}

fn compute_light(column: &ChunkColumn) -> LightComputation {
    // Column sky light: opaque columns block skylight below their topmost
    // opaque block; everything above (air, water, leaves, logs tops) is 15.
    let mut shade = [[0i32; 16]; 16];
    for (z, row) in shade.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            *cell = column
                .highest_in_column(x, z, |b| b.is_sky_opaque())
                .unwrap_or(WORLD_MIN_Y - 1);
        }
    }

    let mut sky_mask_bits = [false; 26];
    let mut empty_sky_bits = [false; 26];
    empty_sky_bits[0] = true; // section below the world is dark
    let mut sky_arrays = Vec::new();

    for section in 0..SECTION_COUNT {
        let base_y = WORLD_MIN_Y + section as i32 * 16;
        let mut layer = vec![0u8; 2048];
        let mut all_zero = true;
        let mut all_full = true;
        let mut index = 0usize;
        for ry in 0..16i32 {
            let y = base_y + ry;
            for row in &shade {
                for &shade_y in row {
                    let value = if y > shade_y { 15u8 } else { 0u8 };
                    if value != 0 {
                        all_zero = false;
                    }
                    if value != 15 {
                        all_full = false;
                    }
                    let byte_index = index / 2;
                    if index.is_multiple_of(2) {
                        layer[byte_index] |= value & 0x0f;
                    } else {
                        layer[byte_index] |= (value & 0x0f) << 4;
                    }
                    index += 1;
                }
            }
        }
        let bit = section + 1;
        if all_full {
            // Unset sections default to full skylight on the client.
        } else if all_zero {
            empty_sky_bits[bit] = true;
        } else {
            sky_mask_bits[bit] = true;
            sky_arrays.push(layer);
        }
    }

    LightComputation {
        sky_mask: mask_bytes(&sky_mask_bits),
        empty_sky_mask: mask_bytes(&empty_sky_bits),
        sky_arrays,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_proto_java::codec::Reader;

    #[test]
    fn generated_chunk_packet_is_valid_26_3_shape() {
        let world = World::new(42);
        let packet = world.java_chunk(0, 0);
        let mut r = Reader::new(&packet);
        assert_eq!(r.read_varint().unwrap(), 0x2E);
        assert_eq!(r.read_i32().unwrap(), 0);
        assert_eq!(r.read_i32().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 3);
        for kind in [1, 5, 4] {
            assert_eq!(r.read_varint().unwrap(), kind);
            assert_eq!(r.read_varint().unwrap(), 37);
            for _ in 0..37 {
                let _ = r.read_i64().unwrap();
            }
        }
        let data = r.read_byte_array(1 << 20).unwrap();
        assert!(data.len() > 64);
        // Parse the 24 sections from data weakly via helper expectations.
        let mut dr = Reader::new(&data);
        for _ in 0..SECTION_COUNT {
            let _block_count = dr.read_i16().unwrap();
            let _fluid_count = dr.read_i16().unwrap();
            let bpe = dr.read_u8().unwrap();
            // read block container
            skip_paletted_container(&mut dr, bpe, 4096);
            let biome_bpe = dr.read_u8().unwrap();
            skip_paletted_container(&mut dr, biome_bpe, 64);
        }
        assert_eq!(dr.remaining(), 0);
        assert_eq!(r.read_count(1024).unwrap(), 0); // block entities
        let _sky_mask = r.read_byte_array(16).unwrap();
        let block_mask = r.read_byte_array(16).unwrap();
        assert!(block_mask.is_empty());
        let _empty_sky = r.read_byte_array(16).unwrap();
        assert_eq!(r.read_byte_array(16).unwrap(), vec![0xff, 0xff, 0xff, 0x03]);
        let sky_count = r.read_count(64).unwrap();
        for _ in 0..sky_count {
            assert_eq!(r.read_byte_array(2048).unwrap().len(), 2048);
        }
        assert_eq!(r.read_count(64).unwrap(), 0);
        r.finish().unwrap();
    }

    fn skip_paletted_container(r: &mut Reader<'_>, bpe: u8, entries: usize) {
        if bpe == 0 {
            let _ = r.read_varint().unwrap();
            return;
        }
        if bpe <= 8 {
            let palette_len = r.read_count(256).unwrap();
            for _ in 0..palette_len {
                let _ = r.read_varint().unwrap();
            }
        }
        let per_long = 64 / bpe as usize;
        let longs = entries.div_ceil(per_long);
        for _ in 0..longs {
            let _ = r.read_i64().unwrap();
        }
    }

    #[test]
    fn chunk_cache_returns_identical_packets() {
        let world = World::new(42);
        let a = world.java_chunk(3, -2);
        let b = world.java_chunk(3, -2);
        assert!(Arc::ptr_eq(&a, &b));
        let c = world.java_chunk(4, -2);
        assert_ne!(a.as_slice(), c.as_slice());
    }

    #[test]
    fn block_overrides_persist_and_invalidate_chunk_cache() {
        let world = World::new(42);
        let spawn = world.spawn();
        let x = spawn.x.floor() as i32;
        let z = spawn.z.floor() as i32;
        let y = spawn.y as i32 - 1;
        let original = world.block_at(x, y, z);
        assert!(original.is_sky_opaque());
        let before = world.java_chunk(x.div_euclid(16), z.div_euclid(16));
        world.set_block(x, y, z, Block::Air);
        assert!(world.block_at(x, y, z).is_air());
        let after = world.java_chunk(x.div_euclid(16), z.div_euclid(16));
        assert_ne!(before.as_slice(), after.as_slice());
        assert!(block_drop_item(original).is_some());
        assert_eq!(placeable_block_for_item(ITEM_DIRT), Some(Block::Dirt));
        assert_eq!(placeable_block_for_item(ITEM_STONE), Some(Block::Stone));
        assert_eq!(
            placeable_block_for_item(ITEM_COBBLESTONE),
            Some(Block::Cobblestone)
        );
        assert_eq!(placeable_block_for_item(999_999), None);
    }

    #[test]
    fn spawn_point_is_on_solid_land() {
        let world = World::new(42);
        let spawn = world.spawn();
        let x = spawn.x.floor() as i32;
        let z = spawn.z.floor() as i32;
        let column = world
            .generator()
            .generate_chunk(x.div_euclid(16), z.div_euclid(16));
        let lx = x.rem_euclid(16) as usize;
        let lz = z.rem_euclid(16) as usize;
        let ground_y = spawn.y as i32 - 1;
        let block = column.get_local(lx, ground_y, lz);
        assert!(
            block.is_sky_opaque(),
            "spawn block should be solid: {block:?}"
        );
        let above = column.get_local(lx, ground_y + 1, lz);
        assert!(
            above.is_air(),
            "spawn must have air above ground: {above:?}"
        );
    }
}
