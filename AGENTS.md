# AGENTS.md

## Project constraints (do not violate)

- This is a from-scratch Rust Minecraft server core: Java 26.3 (protocol 777, TCP 25565) and Bedrock 1.26.70 (protocol 2259, UDP 19132).
- All server core and game/protocol logic stays in Rust. Do not use other server cores (Paper/Pumpkin/Valence/etc.) or Minecraft protocol libraries/crates, and do not copy code/data from Paper/vanilla beyond protocol facts. General-purpose crates (`tokio`, `serde`, `p384`, `flate2`, ...) are allowed.
- **Geyser Standalone** is the only allowed external component: an external Java proxy process bridging Bedrock players to the Rust Java listener. Never move game logic into Java/Paper or commit/bundle `geyser.jar`. Launch scripts start Geyser when installed; release archives ship `geyser/install.sh`, `geyser/install.bat`, and `geyser/config.example.yml` instead of the jar.
- `../paper/paper-26.3-277.jar` (outside the repo) is a read-only version reference; never modify or move it. No Mojang jars or decompiled code in the repo.
- Offline mode only: `server.online_mode=true` must stay rejected. Private use; no plugin/NMS compatibility work.
- User-facing docs/conversation (`readme.md`, `docs/*`, launch scripts) are in Russian; Rust identifiers/comments are in English.

## Release workflow (mandatory on every push)

- Every push to `main` triggers `.github/workflows/release.yml`: tests + Linux musl release build, Windows MSVC release build, then the `publish` job creates a **new** GitHub Release tagged `v<version>` and fails if a release with that tag already exists. Never overwrite/update an existing release.
- Before every push, bump the patch component of `[workspace.package] version` in `Cargo.toml` by one and sync the five `mc-*` package versions in `Cargo.lock` (edit `Cargo.toml`, then run `cargo metadata --offline --format-version 1 >/dev/null`), and commit both with the change so every push has a unique tag.
- Keep the `push` trigger and `publish` job working. After pushing, verify the Actions run succeeds and a new `v<version>` release appears (e.g. `"$HOME/.local/bin/gh" run list`, `run watch <id> --exit-status`, `release list`).
- Release packaging references lowercase `readme.md` (Linux runners are case-sensitive).

## Build / environment

- `.cargo/config.toml` defaults to the `x86_64-unknown-linux-musl` target with `rust-lld` + self-contained musl libc, and uses `tools/rust-lld` for host build scripts/proc-macros. Do not remove/simplify this setup or add crates needing a C toolchain for the final static binary.
- Local Arch host quirk: `tools/host-link/lib*.so` scripts point at Debian `/usr/lib/x86_64-linux-gnu` paths and fail; prefix local cargo commands with `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc` (cc is installed). CI rewrites `.cargo/config.toml` linker paths in its `Adapt linker config` step.
- Source cargo with `. "$HOME/.cargo/env"`. Use `--offline` for dependencies (network/TLS to crates.io is flaky here); all dependencies are cached in `Cargo.lock`, avoid adding new ones and verify `./run.sh` still rebuilds offline if unavoidable.

## Commands

```sh
. "$HOME/.cargo/env"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc  # current Arch host only (see above)

cargo fmt --all
cargo clippy --offline --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace
cargo test --offline --locked -p mc-server bedrock_handshake_login_and_resource_pack_sequence  # focused test
cargo build --offline --locked --release --bin mc-server   # target/x86_64-unknown-linux-musl/release/mc-server
./run.sh                                                   # eula check, auto-rebuild if needed, server.toml
```

- `run.sh` creates `eula.txt` with `eula=false` and refuses to start until it is changed to `eula=true`; rebuilds release when files under `crates/`, `Cargo.toml`, or `Cargo.lock` are newer than the binary; runs `mc-server --config server.toml`. If `geyser/geyser.jar` exists and Java 21+ is available (`PATH` or `GEYSER_JAVA`), it also starts Geyser Standalone (UDP 19132 -> 127.0.0.1:25565); otherwise it prints an install hint and runs Java-only.
- Live smoke tests (stdlib-only Python; start the server first with a matching config, then stop it):
  ```sh
  python3 scripts/smoke_m1.py --java-port 25565 --skip-bedrock
  python3 scripts/smoke_m2.py --port 25565 --view-distance 8
  ```
  `smoke_m2` expects default `world.gamemode="survival"` and default seed/view-distance settings. The native Bedrock listener is disabled by default (`bedrock.enabled=false`) because Geyser owns 19132; only test `--bedrock-port 19132` on another config with the native listener enabled. Do not leave `mc-server`/Geyser processes running on 25565/19132/19133 after testing.

## Architecture / boundaries

- `crates/mc-core`: `Config` (`serde` `deny_unknown_fields`, defaults, validation), protocol constants, `random_seed()`, offline MD5 UUID. `Config::load_or_create` generates and persists a random positive `world.seed` into `server.toml` when the file is missing or `seed = 0`; explicit non-zero seeds are kept; the seed is logged at startup. `[mobs]` (`MobsConfig`: `enabled`, `max_animals`, `max_zombies`, `spawn_interval_secs`) uses `serde(default)` so older configs stay compatible; validation caps limits at 512 and interval at 1..=3600.
- `crates/mc-world`: canonical `Block`, `Biome`, `ChunkColumn`, procedural `WorldGen` (bitmask/fBm terrain, oceans, coast, 8 biomes, trees, bedrock; 24 sections Y=-64..319). No protocol dependency; adapters translate blocks/biomes to wire IDs.
- `crates/mc-proto-java`: Java 777 wire primitives/packets (`packets.rs` handshake/status/login, `configuration.rs`, `play.rs`), plus generated `vanilla_data.rs` (32 synced registries, 773 tags, block-state/biome/entity/damage IDs).
- `crates/mc-proto-bedrock`: `raknet.rs` discovery ping/pong, `session.rs` full reliable RakNet, `crypto.rs` Bedrock 0xFE batches/raw DEFLATE/AES-256-CTR+SHA-256 checksum, `handshake.rs` P-384 ECDH/ES384 JWT, `login.rs` offline login-chain parsing, `packets.rs` login/resource-pack phase only.
- `crates/mc-server`: `main.rs` CLI entrypoint, `lib.rs` `run`/listener binding (Java listener, Bedrock listener, 20 TPS mob task), `java.rs` Java status/login/config/play + session ticks, `bedrock.rs` UDP listener + Bedrock sessions, `state.rs` (`ServerState`: world, mobs, spawn, online guards, player registry + health, dropped items, chat broadcast, shared player damage helper), `mobs.rs` (`MobKind`, physics/AI, spawning, combat, drops, per-player visibility), `inventory.rs` (46-slot window-0 inventory), `world.rs` (Java chunk encoding + bounded 2048-entry chunk cache + bounded 512-entry column cache), `shutdown.rs` (SIGINT/SIGTERM).
- `docs/architecture.md`, `docs/protocol-notes.md`: detailed architecture/wire notes; keep them in sync with behavior changes.

## Behavior and traps

- Java clients must be exactly 26.3 (protocol 777) and must acknowledge known data pack `minecraft:core` version `26.3`; other versions/selections get structured disconnects. Config and play disconnects + system chat use anonymous network-NBT Text Components (plain text = `TAG_String` with Modified UTF-8); login/status still use JSON strings.
- Java 26.3 wire quirks already handled; do not "fix" them back to older formats: light-data BitSets are byte arrays (`BitSet.toByteArray`), paletted containers have no long-array length prefix (1.21.5+), chunk light uses section bit 0 = below world.
- Java world join sends login sequence + chunks then processes client-reported positions; there is **no server-side physics/collision/anti-cheat for players** yet. Java players see each other (Add Entity, Player Info, position/rotation sync, Remove Entities), and streaming past view distance sends `Forget Level Chunk`.
- `world.gamemode` supports survival/creative/adventure/spectator at join. Runtime `/gamemode <survival|creative|spectator|adventure>` (aliases `s/c/a/sp`; `/gm` also accepted) is declared via Play `Commands` (0x10) minimal tree (`gamemode` literal + `mode` brigadier:string arg); changes send Game Event 3 + Player Abilities (creative 0x0D, spectator 0x07) + Player Info Update game-mode action, which Geyser translates for Bedrock.
- Block edits/drops: survival breaks on Player Action status 3 (Stop Destroy Block), creative on status 0 (Start Destroy Block); statuses 1/2 (Change Direction/Abort) do not break; adventure/spectator cannot break/place; air/water/bedrock rejected with block-update revert. Edits live in `World` in-memory overrides (included in future chunk encodes/cache invalidation), broadcast as `Block Update` (0x08) + `Block Changed Ack` (0x04) to all Java sessions. Drops live in `ServerState::dropped_items` (`Add Entity` type 72 + `Set Entity Data` item slot, IDs from `vanilla_data.rs`), visible to late joiners, picked up by the 100 ms per-session tick within 2.5 blocks after delay (block drops 500 ms, player drops 2 s) if `Inventory::can_add`: `Remove Entities` to everyone, item enters the 46-slot window 0 (slots 36–44 hotbar, 45 offhand) with `Set Container Content` (0x12)/`Set Container Slot` (0x14) updates. `Use Item On` (0x42) places supported block items into air/water from selected hotbar/offhand, rejects placing inside the player, broadcasts block, acks sequence, consumes one outside creative; `Set Creative Mode Slot` (0x39) fills creative slots (non-default components unsupported/ignored) and slot `-1` drops the sent creative stack; `Set Carried Item` (0x36) selects hotbar slot.
- Item drops/swap: `Q` (Player Action status 5, Drop Item) drops one from selected hotbar slot, `Ctrl+Q` (status 4, Drop All Items) drops whole stack; `Click Container` (serverbound 0x12) mode 4 on window 0 slots 0–45 also drops via Q/Ctrl+Q (predicted hashed slots decoded/discarded; other modes ignored); `Set Container Slot` updates owner, `Set Equipment` (0x68, main hand slot 0) syncs held item to other Java sessions (existing held items sent to newcomers too). No general inventory Click Container pickup/placement/drag UI, weapon/armor modifiers, knockback, item physics, or disk persistence yet.
- PvP: `Attack` (serverbound 0x01) on nearby player (≤5 blocks, 0.4 s cooldown) deals 2.0; creative/spectator targets are immune and spectators cannot hit. Health (max 20) lives in `PlayerEntry`; hits broadcast `Damage Event` (0x19, damage type `minecraft:player_attack` = 34, cause/direct = attacker entity id + 1), `Hurt Animation` (0x2B), `Swing Animation` (0x7B; `Punch` 0x2E shares swing with 100 ms dedupe), send `Set Health` (0x6A) to victim; 0 HP sends `Combat Death` (0x45) + broadcast slay message. `Client Command` 0 (Perform Respawn) when dead resets health to 20, sends `Respawn` (0x54), teleports to spawn, resends inventory/abilities/health/time + fresh spawn chunk batch, and clears per-player mob visibility so mobs are re-sent. `ServerState::damage_player`/`PlayerDamageSource` is shared by PvP and zombie hits (creative/spectator immunity is enforced in `apply_damage`).
- Mobs (`mc-server/src/mobs.rs`, in-memory only, 20 TPS task in `lib.rs`, cancelled on shutdown): kinds Cow/Pig/Sheep/Chicken/Zombie using generated `ENTITY_TYPE_*` IDs (30/101/114/26/154) and `DAMAGE_TYPE_MOB_ATTACK` = 28; spawn cycle every `mobs.spawn_interval_secs` (default 5 s) while players are online, 20–30 blocks from a random player on solid surface (`GrassBlock/Dirt/Sand/SnowBlock/Stone/Gravel/Sandstone`) with 2 air blocks above, capped by `max_animals` (default 24) and `max_zombies` (default 12); all mobs despawn if no players online, when >96 blocks from every player, or below `WORLD_MIN_Y - 16`. No day/night or light checks. Animals wander near home and refuse water; zombies target nearest `survival`/`adventure` player with health > 0 within 32 blocks, move directly with jumping, attack within 2 blocks once per second for 3.0 via damage type 28 and `Swing Animation`. Player `Attack` on a mob uses 5-block reach and same 0.4 s cooldown, deals 2.0, broadcasts `Damage Event` (type 34) + `Hurt Animation`; mob deaths drop item entities (cow beef+leather, pig porkchop, sheep white wool, chicken feather+raw chicken, zombie rotten flesh) via existing dropped-item flow; `visible: HashMap<Uuid, HashSet<i32>>` sends `Add Entity`/`Entity Position Sync`/`Rotate Head`/`Remove Entities` per Java player within 64 blocks. Mob physics uses `World::block_at` (column cache) with simple AABB-vs-solid, gravity and jumping; no pathfinding, breeding/taming, shearing, equipment, sun burning, skeletons/creepers/explosions, or persistence.
- Bedrock via **Geyser Standalone**: `geyser/config.example.yml` (copied to `geyser/config.yml` on launch when missing) listens on 19132 and connects to the Rust Java listener on 127.0.0.1:25565 with `auth-type: offline`; Rust remains the only game server. Java↔Java visibility is verified; cross-edition translation relies on Geyser handling our Java packets and has not been verified against a live Bedrock client here.
- Native Rust Bedrock listener (`mc-server/src/bedrock.rs`, `crates/mc-proto-bedrock`) implements RakNet discovery/session, compression, encryption, Login and resource-pack exchange only; world-join play packets are unimplemented and `bedrock.enabled=false` by default to free 19132 for Geyser.
- `scripts/smoke_m2.py` covers synthetic Java clients: generation, two-player visibility, `/gamemode`, block break/update/drop broadcast, pickup + hotbar slot, survival/creative placement, held-item sync, Q/Ctrl+Q drop, Click Container Q/Ctrl+Q drop, creative slot `-1` drop, PvP damage/death/respawn, mob spawning/movement/combat/death/drops/zombie attack, movement broadcast, disconnect sync, chat, chunk streaming, and rejections. `smoke_m2` sets `creative` for players around unrelated survival-sensitive checks so wandering zombies cannot break those assertions; it expects default `mobs.enabled=true`. `mc-server` has a synthetic Bedrock handshake UDP test (`bedrock_handshake_login_and_resource_pack_sequence`).

## Generated data

- `crates/mc-proto-java/src/vanilla_data.rs` is generated by `tools/gen-java-26.3-data.py` from official 26.3 data-generator reports + vanilla server jar data (registry/tag names and numeric IDs only). Do not hand-edit; regenerate with the script if IDs must change. `VANILLA_TABLES_JSON=...` enables verification against a captured vanilla packet.
- Embedded vanilla tables are protocol facts; never embed Mojang jars or decompiled code in the repo.
