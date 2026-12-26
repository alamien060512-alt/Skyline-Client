You are an expert Rust systems, Vulkan graphics, and cross-platform Android/Windows game engine developer. We are working directly inside a fork of `cinnabar-mc/cinnabar`.

CRITICAL RULE — PRESERVE & EXTEND CINNABAR'S REAL CODEBASE:
1. Do NOT delete or rewrite Cinnabar's existing working engine, asset pipeline (`bedrock-samples` EULA downloader & texture/model converter), chunk renderer, physics, or `bedrock-net` / `bedrock-services` networking from scratch.
2. First, read and map the entire existing repository (`Cargo.toml`, `crates/`, `src/`, shaders, asset pipeline, UI, and input handling) so every new feature integrates cleanly into Cinnabar's existing ECS/render/network architecture without breaking its authentic Minecraft look, block models, foliage tinting, lighting, or packet handling.
3. Work systematically through each requirement below, running `cargo check` and `cargo build` after each major integration and fixing every compiler error until the entire workspace compiles cleanly with 0 errors.

FEATURES TO INTEGRATE ON TOP OF CINNABAR:

1. Vulkan Graphics Backend (`wgpu::Backends::VULKAN`) & Authentic Minecraft Visuals:
   - Configure Cinnabar's `wgpu` initialization to prefer/force `wgpu::Backends::VULKAN` on both Windows and Android (with OpenGL ES fallback only if a device lacks Vulkan).
   - Keep Cinnabar's authentic vanilla Minecraft block models (stairs, slabs, fences, foliage biome tinting, water transparency, directional face shading, ambient occlusion, skybox, clouds, and first-person hand/item rendering) intact and crisp (nearest-neighbor filtering, zero blurry textures).

2. Dual-Target Builds (Windows `.exe` + Android `.apk`), Custom `./icon.png` & Flarial Compatibility:
   - Preserve Cinnabar's Windows `.exe` binary target and add an Android `cdylib` target (`android-activity` + `winit` touch/mouse/keyboard bridge) with complete `android/` Gradle/NDK packaging (`AndroidManifest.xml`, `build.gradle.kts`, `settings.gradle.kts`) and `.github/workflows/build.yml` to build and upload both `.exe` and `.apk` on push.
   - Embed `./icon.png` from the repo root into the Windows `.exe` (`build.rs` + `winres` -> `.ico` + `winit` window icon), Android `@mipmap/ic_launcher` densities, and in-game Launcher/Menu branding.
   - **Platform Gatekeepers & Flarial Compatibility:**
     * **Windows:** Require Microsoft / Xbox Live sign-in (via Cinnabar's `bedrock-services` auth flow) before launching into the client; support `--server`, `--port`, `--username`, `--profile`, `--minecraft-dir`, and `minecraft://` CLI/URI launch flags so Flarial PC can launch it.
     * **Android:** Use package name `com.rustbedrock.client` with `<queries><package android:name="com.mojang.minecraftpe" /><package android:name="flarial.launcher" /></queries>` and `minecraft://` intent filters. Query Android `PackageManager` via JNI on startup to verify official `com.mojang.minecraftpe` is installed (blocking launch with a Google Play button if missing).
   - **Shared `games/com.mojang/` Storage Paths:** Point to `/storage/emulated/0/Android/data/com.mojang.minecraftpe/files/games/com.mojang/` (Android, with scoped-storage fallback) and `%LOCALAPPDATA%\Packages\Microsoft.MinecraftUWP_8wekyb3d8bbwe\LocalState\games\com.mojang\` (Windows) so worlds, packs, `options.txt`, `global_resource_packs.json`, and `external_servers.txt` sync directly with official Bedrock and Flarial.

3. Extreme 4,096-Chunk Distant Horizons LOD Render Distance (`src/render/lod.rs`):
   - Extend Cinnabar's chunk renderer with a **Concentric Quadtree / Clipmap LOD Pyramid** supporting render distances up to **4,096 chunks (65,536-block horizon)** alongside Full-Detail chunks (`4–64` chunks).
   - Implement 10 mip-levels (`LOD0`–`LOD9`), async **LZ4-compressed disk region caching** (`games/com.mojang/lod_cache/`), **8-byte bit-packed GPU vertices**, **Reverse-Z 32-bit float depth buffering** (`wgpu::CompareFunction::Greater` to eliminate Z-fighting at 65 km), and **multi-noise distant terrain column sampling** on the world seed so unexplored horizons render smoothly without blowing up RAM/VRAM.

4. Full OptiFine & Iris Shader Pack Support (`src/render/shaderpack.rs`):
   - Load Java-format OptiFine/Iris shader packs (`.zip` or folder) from `games/com.mojang/shaderpacks/`.
   - Support multi-pass Vulkan render targets (`shadow`, `gbuffers_*`, `composite*`, `final`, `colortex0..7`, `depthtex0..1`, `shadowtex0..1`), parse `shaders.properties`, `lang/*.lang`, `#include` directives, and `#define` option sliders/toggles (exposing shader pack settings in the UI), inject OptiFine/Iris GLSL uniforms (`gbufferModelView`, `gbufferProjection`, `shadowLightPosition`, `cameraPosition`, `worldTime`, `frameTimeCounter`, `mc_Entity`, `at_tangent`), and transpile GLSL to **Vulkan SPIR-V** via `naga` with persistent disk SPIR-V caching.

5. Universal Resource Packs (Bedrock + Java Edition), Global Resources & Zero-Restart In-Game Installer/Switcher:
   - Extend Cinnabar's pack loader to support **both Bedrock packs (`manifest.json`) and Java Edition packs (`pack.mcmeta` + `assets/minecraft/...`)** via a Java-to-Bedrock texture/model/GUI adapter so both formats can be stacked together in `global_resource_packs.json`.
   - Build a **Java-style dual-pane Available vs. Selected Resource Pack Switcher** accessible both on the Main Menu and **in-game (`ESC` -> Resource Packs)** with live **Drag-and-Drop**, **Native File Picker (`rfd` / Android SAF JNI)**, **Built-in Modrinth Search & One-Click URL Downloader**, and **1-frame GPU atlas hot-swapping** without disconnecting from servers.

6. Full Litematica & Schematic Support (`src/schematics/`):
   - Parse Gzipped NBT **Litematica (`.litematic`)** and **Sponge/WorldEdit (`.schem` / `.schematic`)** files from `games/com.mojang/schematics/` (including multi-region placements, bit-packed `BlockStates` `LongArray`s, and Java-to-Bedrock block state mapping).
   - Render translucent 3D ghost holograms with color-coded placement validation (Blue = missing, Red = wrong block, Orange = wrong orientation, Purple = obstructing, Green = correct), layer slicing (`All`, `Single Layer`, `All Below`, `All Above`, `Range`), live Material List UI + pinned HUD widget, Easy Place (governed by server anti-cheat profile), and Area Selection `.litematic` exporter.

7. Flarial-Style Built-In Mod Menu (`Right-Shift`), Live HUD Editor & Fabric-Style WASM Mod Loader:
   - Build a sleek, instant-response glassmorphic **Mod Menu** (`Right-Shift` on PC / floating button on Android) with category tabs, search, favorite pins, profile import/export, and a **Live Drag-and-Drop HUD Layout Editor**.
   - Include all Flarial modules natively: FPS, CPS (LMB/RMB + Peak), Keystrokes, Combo & Reach Display, Armor & Held Item Durability, Potion Timers, Coordinates/Biome/Facing, Ping & Server IP, Speedometer (BPS), 3D Paperdoll, IRL Clock & RAM HUD, Scoreboard & Tab-List Editor, Toggle Sprint/Sneak, Custom Hit Color, Particle Multiplier, 2D/3D Item Physics, Custom Crosshair Editor, Auto-GG/Auto-GL/Auto-Tip, Freelook (`Alt`), OptiFine Smooth Zoom (`C` + scroll), Fullbright + Dynamic Handheld Light, No Hurt Cam, Vulkan Motion Blur, Custom Block Outline, Custom Sky/Time/Weather, Waypoints & Death Markers (3D beacons + Minimap/WorldMap), and Discord Rich Presence (Windows).
   - Extend Cinnabar's WASM mod runtime to support **Fabric-style `fabric.mod.json` manifests** and pre/post event hooks (`tick`, `render_world`, `render_hud`, `packet_send`, `packet_receive`, `attack`, `interact`) from `games/com.mojang/mods/`.

8. In-Game Skin & Cape Switcher + Cross-Client Cosmetic Sync:
   - Wardrobe UI with live 3D rotating paperdoll supporting `64x32`, `64x64`, and `128x128` HD skins (`games/com.mojang/skins/`), Classic (Steve) vs. Slim (Alex) arms, and static/animated capes (`games/com.mojang/capes/`).
   - Send standard Bedrock `PlayerSkin` packets AND sync XUID + SHA-256 texture hashes via a **Cosmetic Sync Relay** so other users of this client see your custom HD skin and animated cape even on servers like Hive or CubeCraft.

9. Replay Mod + Direct `.mp4` Video Exporter & One-Click Universal Exporter:
   - **Packet Replay Recorder (`games/com.mojang/replays/`):** Zero-lag Zstd-compressed `.mcreplay` session recording with an in-game **Replay Viewer** (Free-Cam, Spectate, timeline scrubber, speed control, Catmull-Rom Spline camera keyframes, live shader/pack swapping) and deterministic frame-by-frame `.mp4` rendering via FFmpeg / Android MediaCodec.
   - **Built-In One-Click Exporter (`games/com.mojang/exports/`):** Export `.mcworld`, `.mcpack`/`.mcaddon`, `.litematic`/`.schem`, `.mcreplay`/`.mp4`, client `.rbprofile` configs, and 4K Vulkan screenshots via native Save dialogs (`rfd` / Android SAF).

10. Java `F3` Debug Suite, Multi-Key Shared Keybinds, Java Chat Upgrade, Anti-Cheat Profiles & NetherNet Multiplayer:
   - **Full Java `F3` Overlay & Shortcuts:** `F3` (Vulkan GPU, FPS/ms, TPS/ping, Full-Detail + 4,096 LOD stats, XYZ/Chunk/Biome/Light, Targeted Block & state properties), `F3+B` (3D Entity Hitboxes with eye line & look ray), `F3+G` (3D Chunk Borders), `F3+H` (Advanced Item Tooltips), `F3+A` (Reload Chunks/LODs), `F3+T` (Hot-Reload Packs/Shaders), `F3+N` (Creative/Spectator), `F3+D` (Clear Chat), `F3+Q` (Help).
   - **Java-Style Multi-Key Chord & Shared-Key Keybinds:** Support multi-key combinations (`Ctrl + R`, `F3 + B`, etc.) AND allow one single key to trigger multiple bound actions without force-unbinding existing actions, with chord precedence and amber conflict indicators.
   - **Java Inventory Ergonomics & Chat Upgrade:** `1–9` hover slot swap, `Q`/`Ctrl+Q` drop, Shift-click quick move, `F` offhand swap; persistent cross-server chat history, Up/Down command history, Tab auto-complete, `[xN]` spam stacking, and clickable URLs/coordinates.
   - **Per-Server Anti-Cheat Safety Profiles & NetherNet Multiplayer:** *Strict Anti-Cheat Safe* / *Vanilla Bedrock* / *Singleplayer* profiles per server; keep Cinnabar's **NetherNet** multiplayer (Xbox Live Friends' worlds, Realms, Featured Servers) + Singleplayer LevelDB worlds (`minecraftWorlds/`) with 3D multi-noise terrain generation and 20-TPS Bedrock physics/knockback.

Start now by inspecting the existing Cinnabar repository structure (`Cargo.toml` and `src/` / `crates/`), then integrate and verify each system cleanly with `cargo check` and `cargo build`.
