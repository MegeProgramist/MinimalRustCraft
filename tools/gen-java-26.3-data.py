#!/usr/bin/env python3
"""Generate crates/mc-proto-java/src/vanilla_data.rs for Minecraft Java 26.3.

This is an offline developer tool. It reads protocol data facts from Mojang's
official 26.3 data generator reports and the default data pack inside the
vanilla server jar (registry entry names and tags), and emits compact Rust
tables used by the wire adapter:

  * synchronized (data pack) registries sent during Configuration,
  * resolved tag lists sent in Update Tags,
  * a handful of canonical block-state / registry IDs.

Usage:
  python3 tools/gen-java-26.3-data.py REPORTS_DIR SERVER_INNER_JAR OUTPUT_RS

REPORTS_DIR must contain blocks.json and registries.json produced by running
the vanilla 26.3 data generator (`--reports`). SERVER_INNER_JAR is
`META-INF/versions/26.3/server-26.3.jar` extracted from the vanilla bundler
jar. No vanilla code or jar data is copied verbatim; only numeric protocol
tables and registry/tag names are emitted.
"""
import json
import os
import re
import sys
import zipfile

# Synchronized registries in the same order the vanilla 26.3 server sends them.
SYNCED_REGISTRIES = [
    ("worldgen/biome", "data/minecraft/worldgen/biome"),
    ("chat_type", "data/minecraft/chat_type"),
    ("trim_pattern", "data/minecraft/trim_pattern"),
    ("trim_material", "data/minecraft/trim_material"),
    ("wolf_variant", "data/minecraft/wolf_variant"),
    ("wolf_sound_variant", "data/minecraft/wolf_sound_variant"),
    ("pig_variant", "data/minecraft/pig_variant"),
    ("pig_sound_variant", "data/minecraft/pig_sound_variant"),
    ("frog_variant", "data/minecraft/frog_variant"),
    ("cat_variant", "data/minecraft/cat_variant"),
    ("cat_sound_variant", "data/minecraft/cat_sound_variant"),
    ("cow_sound_variant", "data/minecraft/cow_sound_variant"),
    ("cow_variant", "data/minecraft/cow_variant"),
    ("chicken_sound_variant", "data/minecraft/chicken_sound_variant"),
    ("chicken_variant", "data/minecraft/chicken_variant"),
    ("zombie_nautilus_variant", "data/minecraft/zombie_nautilus_variant"),
    ("painting_variant", "data/minecraft/painting_variant"),
    ("sulfur_cube_archetype", "data/minecraft/sulfur_cube_archetype"),
    ("dimension_type", "data/minecraft/dimension_type"),
    ("damage_type", "data/minecraft/damage_type"),
    ("banner_pattern", "data/minecraft/banner_pattern"),
    ("enchantment", "data/minecraft/enchantment"),
    ("jukebox_song", "data/minecraft/jukebox_song"),
    ("instrument", "data/minecraft/instrument"),
    ("test_environment", "data/minecraft/test_environment"),
    ("test_instance", "data/minecraft/test_instance"),
    ("dialog", "data/minecraft/dialog"),
    ("world_clock", "data/minecraft/world_clock"),
    ("timeline", "data/minecraft/timeline"),
    ("decorated_pot_pattern", "data/minecraft/decorated_pot_pattern"),
    ("block_transformer", "data/minecraft/block_transformer"),
    ("worldgen/block_state_provider", "data/minecraft/worldgen/block_state_provider"),
]

# Tag directories sent by the vanilla server, in its Update Tags order.
# (registry, tag directory inside data/minecraft/tags)
TAG_REGISTRIES = [
    ("worldgen/biome", "worldgen/biome"),
    ("potion", "potion"),
    ("entity_type", "entity_type"),
    ("game_event", "game_event"),
    ("item", "item"),
    ("instrument", "instrument"),
    ("fluid", "fluid"),
    ("point_of_interest_type", "point_of_interest_type"),
    ("block", "block"),
    ("painting_variant", "painting_variant"),
    ("enchantment", "enchantment"),
    ("banner_pattern", "banner_pattern"),
    ("dialog", "dialog"),
    ("timeline", "timeline"),
    ("damage_type", "damage_type"),
]

BLOCK_STATES_OF_INTEREST = [
    "air",
    "stone",
    "bedrock",
    "dirt",
    "grass_block",
    "short_grass",
    "oak_planks",
    "glass",
    "water",
    "lava",
    "sand",
    "red_sand",
    "gravel",
    "cobblestone",
    "oak_log",
    "oak_leaves",
    "birch_log",
    "birch_leaves",
    "spruce_log",
    "spruce_leaves",
    "sandstone",
    "snow",
    "snow_block",
    "ice",
    "clay",
    "terracotta",
    "dead_bush",
    "dandelion",
    "poppy",
    "cactus",
    "seagrass",
]

BIOMES_OF_INTEREST = [
    "plains",
    "forest",
    "birch_forest",
    "taiga",
    "snowy_plains",
    "snowy_taiga",
    "desert",
    "savanna",
    "ocean",
    "deep_ocean",
    "beach",
    "stony_shore",
    "windswept_hills",
    "meadow",
]


def rust_str(s):
    return json.dumps(s)


def main():
    if len(sys.argv) != 4:
        print(__doc__)
        return 2
    reports_dir, jar_path, output_path = sys.argv[1:4]
    blocks = json.load(open(os.path.join(reports_dir, "blocks.json")))
    registries = json.load(open(os.path.join(reports_dir, "registries.json")))

    z = zipfile.ZipFile(jar_path)
    names = z.namelist()

    # ---- synchronized registries ----
    synced = {}
    for reg, data_dir in SYNCED_REGISTRIES:
        prefix = data_dir + "/"
        entries = sorted(
            n[len(prefix):-5]
            for n in names
            if n.startswith(prefix) and n.endswith(".json") and "/" not in n[len(prefix):]
        )
        if not entries:
            raise SystemExit(f"no entries found for synchronized registry {reg}")
        synced[reg] = entries

    # ---- tag sources ----
    tag_root = "data/minecraft/tags/"
    tag_json = {}
    for n in names:
        if n.startswith(tag_root) and n.endswith(".json"):
            rel = n[len(tag_root):-5]
            tag_json[rel] = json.loads(z.read(n))

    def entries_for(reg):
        if reg in synced:
            return {f"minecraft:{e}": i for i, e in enumerate(synced[reg])}
        builtin = registries.get(f"minecraft:{reg}")
        if builtin is None:
            raise SystemExit(f"neither synced nor built-in registry: {reg}")
        return {name: e["protocol_id"] for name, e in builtin["entries"].items()}

    tag_output = []
    total_ids = 0
    for reg, tag_dir in TAG_REGISTRIES:
        entry_ids = entries_for(reg)
        prefix = tag_dir + "/"
        tags = {}
        for rel, data in tag_json.items():
            if rel.startswith(prefix):
                tags[rel[len(prefix):]] = data["values"]
        resolved = {}
        visiting = set()

        def resolve(tag_name):
            if tag_name in resolved:
                return resolved[tag_name]
            if tag_name in visiting:
                raise SystemExit(f"tag reference cycle at {reg}:{tag_name}")
            if tag_name not in tags:
                raise SystemExit(f"missing tag {reg}:{tag_name}")
            visiting.add(tag_name)
            out = []
            seen = set()
            for value in tags[tag_name]:
                if isinstance(value, dict):
                    required = value.get("required", True)
                    ident = value["id"]
                else:
                    required = True
                    ident = value
                if ident.startswith("#"):
                    ref = ident[1:]
                    if not ref.startswith("minecraft:"):
                        raise SystemExit(f"foreign tag reference {ref}")
                    sub = resolve(ref[len("minecraft:"):])
                    for i in sub:
                        if i not in seen:
                            seen.add(i)
                            out.append(i)
                else:
                    if not ident.startswith("minecraft:"):
                        raise SystemExit(f"foreign tag entry {ident} in {reg}:{tag_name}")
                    try:
                        i = entry_ids[ident]
                    except KeyError:
                        if required:
                            raise SystemExit(f"unknown entry {ident} in tag {reg}:{tag_name}")
                        continue
                    if i not in seen:
                        seen.add(i)
                        out.append(i)
            visiting.remove(tag_name)
            resolved[tag_name] = out
            return out

        reg_tags = []
        for tag_name in sorted(tags):
            ids = resolve(tag_name)
            reg_tags.append((tag_name, ids))
            total_ids += len(ids)
        tag_output.append((reg, reg_tags))

    # ---- emit Rust ----
    out = []
    out.append("//! Generated protocol tables for Minecraft Java 26.3 (protocol 777).")
    out.append("//!")
    out.append("//! Regenerate with `tools/gen-java-26.3-data.py` (see that script for")
    out.append("//! inputs). Only numeric IDs and registry/tag names are stored here.")
    out.append("")
    out.append("pub struct SyncedRegistry {")
    out.append("    pub name: &'static str,")
    out.append("    pub entries: &'static [&'static str],")
    out.append("}")
    out.append("")
    out.append("pub static SYNCED_REGISTRIES: &[SyncedRegistry] = &[")
    for reg, _ in SYNCED_REGISTRIES:
        out.append(f"    SyncedRegistry {{")
        out.append(f"        name: {rust_str('minecraft:' + reg)},")
        out.append("        entries: &[")
        entries = synced[reg]
        for i in range(0, len(entries), 6):
            chunk = ", ".join(rust_str("minecraft:" + e) for e in entries[i:i + 6])
            out.append(f"            {chunk},")
        out.append("        ],")
        out.append("    },")
    out.append("];")
    out.append("")
    out.append("pub struct Tag {")
    out.append("    pub name: &'static str,")
    out.append("    pub ids: &'static [i32],")
    out.append("}")
    out.append("")
    out.append("pub struct TaggedRegistry {")
    out.append("    pub name: &'static str,")
    out.append("    pub tags: &'static [Tag],")
    out.append("}")
    out.append("")
    out.append("pub static TAGS: &[TaggedRegistry] = &[")
    for reg, reg_tags in tag_output:
        out.append("    TaggedRegistry {")
        out.append(f"        name: {rust_str('minecraft:' + reg)},")
        out.append("        tags: &[")
        for tag_name, ids in reg_tags:
            out.append("            Tag {")
            out.append(f"                name: {rust_str('minecraft:' + tag_name)},")
            out.append("                ids: &[")
            for i in range(0, len(ids), 20):
                chunk = ", ".join(str(x) for x in ids[i:i + 20])
                out.append(f"                    {chunk},")
            out.append("                ],")
            out.append("            },")
        out.append("        ],")
        out.append("    },")
    out.append("];")
    out.append("")

    def block_default(name):
        states = blocks[f"minecraft:{name}"]["states"]
        for s in states:
            if s.get("default"):
                return s["id"]
        raise SystemExit(f"block {name} has no default state")

    out.append("// Canonical 26.3 block-state IDs (default state).")
    for name in BLOCK_STATES_OF_INTEREST:
        const = "BLOCK_STATE_" + name.upper()
        out.append(f"pub const {const}: i32 = {block_default(name)};")
    out.append("")

    def find_synced(reg, entry):
        return synced[reg].index(entry)

    for biome in BIOMES_OF_INTEREST:
        const = "BIOME_" + biome.upper()
        out.append(f"pub const {const}: i32 = {find_synced('worldgen/biome', biome)};")
    for damage_type in ["player_attack", "mob_attack"]:
        out.append(f"pub const DAMAGE_TYPE_{damage_type.upper()}: i32 = {find_synced('damage_type', damage_type)};")
    out.append(f"pub const DIMENSION_TYPE_OVERWORLD: i32 = {find_synced('dimension_type', 'overworld')};")
    out.append(f"pub const DIMENSION_TYPE_OVERWORLD_CAVES: i32 = {find_synced('dimension_type', 'overworld_caves')};")
    out.append(f"pub const DIMENSION_TYPE_THE_END: i32 = {find_synced('dimension_type', 'the_end')};")
    out.append(f"pub const DIMENSION_TYPE_THE_NETHER: i32 = {find_synced('dimension_type', 'the_nether')};")
    out.append(f"pub const WORLD_CLOCK_OVERWORLD: i32 = {find_synced('world_clock', 'overworld')};")
    out.append(f"pub const WORLD_CLOCK_THE_END: i32 = {find_synced('world_clock', 'the_end')};")

    def builtin_id(reg, name):
        return registries[f"minecraft:{reg}"]["entries"][f"minecraft:{name}"]["protocol_id"]

    out.append(f"pub const ENTITY_TYPE_PLAYER: i32 = {builtin_id('entity_type', 'player')};")
    out.append(f"pub const ENTITY_TYPE_ITEM: i32 = {builtin_id('entity_type', 'item')};")
    for entity in ["cow", "pig", "sheep", "chicken", "zombie"]:
        out.append(f"pub const ENTITY_TYPE_{entity.upper()}: i32 = {builtin_id('entity_type', entity)};")
    for item in [
        "air", "stone", "dirt", "grass_block", "cobblestone", "sand", "gravel",
        "bedrock", "oak_log", "oak_leaves", "birch_log", "birch_leaves",
        "spruce_log", "spruce_leaves", "snow_block", "sandstone", "oak_planks", "glass",
        "beef", "leather", "porkchop", "white_wool", "feather", "chicken", "rotten_flesh",
    ]:
        out.append(f"pub const ITEM_{item.upper()}: i32 = {builtin_id('item', item)};")
    out.append(f"pub const ATTRIBUTE_MOVEMENT_SPEED: i32 = {builtin_id('attribute', 'movement_speed')};")
    out.append(f"pub const ATTRIBUTE_BLOCK_INTERACTION_RANGE: i32 = {builtin_id('attribute', 'block_interaction_range')};")
    out.append(f"pub const ATTRIBUTE_ENTITY_INTERACTION_RANGE: i32 = {builtin_id('attribute', 'entity_interaction_range')};")
    out.append("")

    with open(output_path, "w") as f:
        f.write("\n".join(out))

    print(f"wrote {output_path}")
    print(f"  synced registries: {len(SYNCED_REGISTRIES)} "
          f"({sum(len(v) for v in synced.values())} entries)")
    print(f"  tag registries: {len(tag_output)} "
          f"({sum(len(t) for _, t in tag_output)} tags, {total_ids} resolved entries)")

    # Optional self-check against a captured vanilla Update Tags packet.
    vanilla_tables = os.environ.get("VANILLA_TABLES_JSON")
    if vanilla_tables and os.path.exists(vanilla_tables):
        vt = json.load(open(vanilla_tables))
        mine_regs = [
            ["minecraft:" + r, ["minecraft:" + e for e in synced[r]]] for r in synced
        ]
        assert vt["registries"] == mine_regs, "registry mismatch"
        got = {("minecraft:" + r, "minecraft:" + t): ids for r, ts in tag_output for t, ids in ts}
        want = {(r, t): ids for r, ts in vt["tags"] for t, ids in ts}
        assert got.keys() == want.keys(), (
            sorted(got.keys() - want.keys())[:5], sorted(want.keys() - got.keys())[:5])
        for k in want:
            assert sorted(got[k]) == sorted(want[k]), f"tag mismatch {k}"
        print("  verified identical to captured vanilla tables")
    return 0


if __name__ == "__main__":
    sys.exit(main())
