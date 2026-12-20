# AGENTS.md

## Project constraints (do not violate)

- This is a from-scratch Rust Minecraft server core: Java 26.3 (protocol 777, TCP 25565) and Bedrock 1.26.70 (protocol 2259, UDP 19132).
- The server core and all game/protocol logic are 100% Rust. The user explicitly allowed **Geyser Standalone** (external Java bridge) for Bedrock→Java↔Bedrock players; keep it strictly as an external proxy process, never move game logic into Java/Paper or use any other server core. Do **not** copy code/data from Paper/vanilla beyond protocol facts, and do not use other server cores (Pumpkin, Valence, etc.) or Minecraft protocol libraries/crates. General-purpose crates (`tokio`, `p384`, `flate2`, ...) are allowed.
- `paper-26.3-277.jar` is a read-only version reference; never modify or move it.
- Offline mode only; `server.online_mode=true` must stay rejected. Private use; no plugin/NMS compatibility work.
- Every push to `main` must run the GitHub Actions build-and-release pipeline (`.github/workflows/release.yml`): tests + Linux release build, Windows release build, and immediate publishing of a new GitHub Release via the `publish` job. Each push must create a brand-new release, never update or overwrite an existing release: before every push increment the patch component of `[workspace.package] version` in `Cargo.toml` by one (for example `0.2.2` -> `0.2.3` -> `0.2.4`) and update the workspace package versions in `Cargo.lock`; the workflow publishes tag `v<version>` and fails if that release already exists. Keep the `push` trigger and `publish` job working, and verify the workflow succeeds after every push. Release packaging must reference the actual lowercase `readme.md` path (Linux runners are case-sensitive).
- User conversation/docs (`README.md`, `docs/*`) are in Russian; Rust identifiers/comments are English.

## Build / environment gotchas

- The build host has **no C compiler/linker**. Static musl target and host linker wrapping are configured in `.cargo/config.toml` + `tools/rust-lld` + `tools/host-link/`. Do not simplify/remove these or add crates needing a C toolchain.
- Toolchain paths in `.cargo/config.toml` assume `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu`; source cargo with `. "$HOME/.cargo/env"`.
- Network/TLS to crates.io is flaky here (IPv6 issues); use `--offline`. All dependencies in `Cargo.lock` are cached. Prefer avoiding new dependencies; if unavoidable, verify `./run.sh` still rebuilds offline.
- Build scripts/proc-macros need host linking; normal `cargo build` works via the wrapper. Release binary: `target/x86_64-unknown-linux-musl/release/mc-server`.

## Commands

```sh
. "$HOME/.cargo/env"
cargo fmt --all
cargo clippy --offline --workspace --all-targets -- -D warnings
cargo test --offline --workspace
cargo test --offline -p mc-server <test_name>   # focused test (e.g. bedrock_handshake)
cargo build --offline --release
./run.sh                                        # auto-rebuilds if sources newer; uses server.toml
```

- `run.sh` rebuilds release when files under `crates/`, `Cargo.toml`, or `Cargo.lock` are newer than the binary; otherwise runs it directly with `--config server.toml`.
- Live smoke tests (stdlib-only Python; start server first on matching config, then stop it):
  ```sh
  python3 scripts/smoke_m1.py --java-port 25565 --skip-bedrock
  python3 scripts/smoke_m2.py --port 25565 --view-distance 8
  ```
  Default `server.toml` disables the Rust built-in Bedrock listener (`bedrock.enabled=false`) because Geyser owns 19132; use `--bedrock-port 19132` without `--skip-bedrock` only when testing the built-in listener on another config. `smoke_m2` expects `world.gamemode="survival"` and default seed/settings. Do not leave `mc-server`/`java`/Geyser processes running on 25565/19132/19133 after testing.

## Architecture / boundaries

- `crates/mc-core`: `Config` (serde `deny_unknown_fields`, defaults), protocol constants, MD5 offline UUID.
- `crates/mc-world`: canonical `Block`, `Biome`, `ChunkColumn`, procedural `WorldGen` (bitmask/fBm terrain, oceans, coast, 8 biomes, trees, bedrock; 24 sections Y=-64..319). No protocol dependency; adapters translate blocks/biomes to wire IDs.
- `crates/mc-proto-java`: Java 777 wire primitives/packets: `packets.rs` (handshake/status/login), `configuration.rs`, `play.rs`, plus generated `vanilla_data.rs` (32 synced registries, 773 tags, block-state/biome constants).
- `crates/mc-proto-bedrock`: `raknet.rs` (discovery ping/pong), `session.rs` (full reliable RakNet), `crypto.rs` (Bedrock 0xFE batches, raw DEFLATE, AES-256-CTR + SHA-256 checksum), `handshake.rs` (P-384 ECDH/ES384 JWT), `login.rs` (offline login-chain parsing), `packets.rs` (login/resource-pack phase only).
- `crates/mc-server`: `main.rs` entrypoint, `java.rs` (status/login/config/play, Java multiplayer visibility + chunk streaming), `bedrock.rs` (UDP listener + Bedrock sessions), `state.rs` (`ServerState`: world, spawn, online guards, shared player registry, chat broadcast), `world.rs` (Java chunk encoding + bounded chunk cache).
- `docs/architecture.md`, `docs/protocol-notes.md`: detailed wire facts; keep them in sync with behavior changes.

## Current behavior and traps

- Java clients must be exactly 26.3 and must acknowledge known pack `minecraft:core` version `26.3`; other versions get structured disconnects. Config and play disconnects + system chat use anonymous network-NBT Text Components (plain text = TAG_String with Modified UTF-8); login/status still use JSON strings.
- Java 26.3 quirks already handled; don't "fix" them back to older formats: light-data BitSets are encoded as byte arrays (`BitSet.toByteArray`), paletted containers have no long-array length prefix (1.21.5+), chunk light uses section bit 0 = below world.
- Java world join sends login sequence + chunks then processes client-reported positions; there is **no server-side physics/collision/anti-cheat** yet. Java players see each other (Add Entity, Player Info, position/rotation sync, remove), and cross-chunk streaming sends `Forget Level Chunk`.
- `Config::load_or_create` generates a random positive `world.seed` and writes it into `server.toml` when the file is missing or `seed = 0`; explicit non-zero seeds are kept. The seed is logged at startup.
- `world.gamemode` supports survival/creative/adventure/spectator at join. Runtime switching: `/gamemode <survival|creative|spectator|adventure>` (aliases `s/c/a/sp`; `/gm` also accepted), declared to the client via Play `Commands` (0x10) with a minimal tree (`gamemode` literal + `mode` brigadier:string argument). Mode changes send Game Event 3 + Player Abilities (creative 0x0D, spectator 0x07) + Player Info Update game-mode action to Java clients; Geyser translates them for Bedrock players.
- Block breaking, drops, pickup and placement: survival breaks on Player Action status 2 (Finished Digging), creative on status 0 (Started Digging); adventure/spectator cannot break/place; air/water/bedrock are rejected with a block-update revert to the sender. Block edits live in `World` overrides (in-memory, included in future chunk encodes/cache invalidation) and broadcast `Block Update` (0x08) + `Block Changed Ack` (0x04) to all Java sessions (so Geyser forwards to Bedrock). Drops are tracked in `ServerState::dropped_items` (Add Entity type 72 + Set Entity Data item slot, item IDs from `vanilla_data.rs`), sent to late joiners, and picked up by the per-session 100 ms tick after 500 ms within 2.5 blocks: Remove Entities is sent to everyone and the item enters the player's 46-slot window-0 inventory (slots 36–44 hotbar, 45 offhand) with Set Container Content (0x12)/Set Container Slot (0x14) updates. `Use Item On` (0x42) places supported block items into air/water from the selected hotbar/offhand slot, rejects placing inside the player, broadcasts the new block, acks the sequence, and consumes one item outside creative; `Set Creative Mode Slot` (0x39) supplies creative items (components other than defaults are unsupported/ignored) and slot `-1` drops the sent creative item stack; `Set Carried Item` (0x36) selects the hotbar slot. Canonical blocks include Cobblestone/OakPlanks/Glass for placement. `Q` (Player Action status 4) drops one item from the selected hotbar slot and `Ctrl+Q` (status 3) drops the whole stack; `Click Container` (serverbound 0x12) mode 4 on window 0 slots 0–45 also drops via Q/Ctrl+Q (hashed predicted slots are decoded and discarded; other modes are ignored): `Set Container Slot` updates the owner, `Set Equipment` (0x68, main hand slot 0) syncs the held item to other Java sessions (existing held items are also sent to newcomers), and the dropped item entity uses a 2 s pickup delay. PvP: `Attack` (serverbound 0x01) on a nearby player (≤5 blocks, 0.4 s cooldown) deals 2.0 damage; creative/spectator targets are immune and spectator attackers cannot hit. Health (20 max) lives in `PlayerEntry`; hits broadcast `Damage Event` (0x19, damage_type `minecraft:player_attack` = 34, source cause/direct = attacker entity id + 1), `Hurt Animation` (0x2B) and `Swing Animation` (0x7B; `Punch` 0x2E also triggers swing with 100 ms dedupe), send `Set Health` (0x6A) to the victim, and on 0 HP send `Combat Death` (0x45) + broadcast a slay message. `Client Command` 0 (Perform Respawn) when dead resets health to 20, sends `Respawn` (0x54), teleports to spawn, resends inventory/abilities/health/time and a fresh spawn chunk batch. There is no general inventory Click Container pickup/placement/drag UI, weapon/armor damage modifiers, knockback, item/mob physics or disk persistence yet.
- Bedrock players are served through **Geyser Standalone** (`geyser/config.yml`, `tools/setup-geyser.sh`, launched by `run.sh` when `geyser/geyser.jar` exists and Java 21+ is available via `PATH` or `GEYSER_JAVA`). Release archives (`mc-server-<tag>-linux-x86_64.zip` / `-windows-x86_64.zip`, built by `.github/workflows/release.yml` with `packaging/linux/run.sh` and `packaging/windows/run.bat`) include `geyser/install.sh`, `geyser/install.bat` and `geyser/config.example.yml` instead of the Geyser jar; users run the install script in the `geyser` folder to download the official Geyser Standalone into `geyser/geyser.jar`. Without the jar, `run.sh`/`run.bat` print an install hint (via the `geyser` folder) and run the server Java-only. The jar is never committed or bundled in release archives. Geyser listens on 19132 (RakNet+NetherNet) and connects to the Rust Java listener on 127.0.0.1:25565 with `auth-type: offline`; Rust core remains the only game server. Java↔Java visibility is verified; cross-edition visibility relies on Geyser translating our Java packets (Add Entity/Player Info/movement/chunks) and has not been verified against a live Bedrock client in this environment.
- The native Rust Bedrock listener (`mc-server/src/bedrock.rs`, `crates/mc-proto-bedrock`) still implements RakNet discovery/session, compression, encryption, Login and resource-pack exchange only; its world-join play packets are unimplemented. It is disabled by default in `server.toml` to free 19132 for Geyser.
- `scripts/smoke_m2.py` includes synthetic Java client checks for generation, two-player visibility, `/gamemode`, block breaking with block-update/item-drop broadcast, pickup (removed for all + hotbar slot), survival and creative block placement broadcast, held-item equipment sync, Q drop, inventory Click Container drop/Ctrl+Q and creative slot -1 drop, PvP damage/death/respawn, movement broadcast, disconnect sync, chat, chunk streaming, and rejections; `mc-server` has an end-to-end synthetic Bedrock handshake UDP test (`bedrock_handshake_login_and_resource_pack_sequence`).

## Generated data

- `crates/mc-proto-java/src/vanilla_data.rs` is generated by `tools/gen-java-26.3-data.py` from official 26.3 data-generator reports + vanilla server jar data (registry/tag names and numeric IDs only). Do not hand-edit it; regenerate with the script if IDs must change. `VANILLA_TABLES_JSON=...` enables verification against a captured vanilla packet.
- Embedded vanilla tables are protocol facts; don't embed Mojang jars or decompiled code in the repo.
