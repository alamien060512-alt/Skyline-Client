# RustBedrock

A Minecraft: Bedrock Edition compatible launcher and client in Rust for Windows and Android. It
renders with Vulkan, joins NetherNet sessions, opens Bedrock worlds and contains no Minecraft files.

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.

## Get it

Every push builds both apps. Open the latest **Build** run under *Actions* and download
`RustBedrock-windows-x64` or `RustBedrock-android-arm64`.

- **Windows** asks you to sign in with the Microsoft account that owns Minecraft.
- **Android** (8.0 or newer, 64-bit) needs the official Minecraft app to be installed.

On first start RustBedrock asks you to accept the Minecraft EULA, then downloads Mojang's public
sample pack (160 MB) for textures. Until then it shows placeholder art.

## Build it

| Target | Command |
| --- | --- |
| Windows | `cargo build --release` (Rust stable, NASM and CMake) |
| Android | `cd android && ./gradlew assembleRelease` (JDK 21, NDK 27.2.12479018, `cargo install cargo-ndk`) |
| Tests | `cargo test` (rendering tests skip themselves without a Vulkan driver) |
| Live-service tests | `cargo test --test online -- --ignored` |

The APK is signed with the local debug key unless `RUSTBEDROCK_KEYSTORE`,
`RUSTBEDROCK_KEYSTORE_PASSWORD`, `RUSTBEDROCK_KEY_ALIAS` and `RUSTBEDROCK_KEY_PASSWORD` are set.
Builds signed with different keys cannot update each other.

## Launch options

```
rustbedrock --server <host> --port <port> --username <name> --profile <name> --minecraft-dir <path>
rustbedrock "minecraft://connect?serverUrl=<host>&serverPort=<port>"
```

`rustbedrock://` is registered on Windows. `minecraft://` is registered only when no other app, such
as the official game, already handles it.

## Keys

| Key | Action | Key | Action |
| --- | --- | --- | --- |
| Right Shift | Mod menu | F3 (+ B G H A T N D Q) | Debug overlay and combos |
| Right Shift + H | HUD editor | Ctrl + R | Start or stop a replay |
| M | Litematica | C / Alt | Zoom / freelook |
| F2 | 4K screenshot | R | Reload shaders |

Everything can be rebound under *Controls*. An action can have several chords, one key can drive
several actions, and the longest matching chord wins.

## Files

Data lives in the game's own `games/com.mojang` folder when it is writable: `minecraftWorlds`,
`resource_packs`, `java_resource_packs`, `behavior_packs`, `shaderpacks`, `schematics`, `replays`,
`videos`, `skins`, `capes`, `mods`, `profiles` and `exports`. Otherwise RustBedrock uses
`./games/com.mojang` on Windows and its own storage on Android. A world made in Minecraft is backed
up to `exports/` before RustBedrock opens it for the first time.

## Mods

A mod is a `.wasm` file or an `.rbmod` zip with a `fabric.mod.json`, placed in `mods/`. Java Fabric
mods do not run. Mods are sandboxed: no files, no network, limited memory and time.
`src/mods/fabric_loader.rs` documents the interface and `src/mods/events.rs` lists the hooks.
Settings declared under `custom.modmenu.config` appear in the mod menu.

## Known limits

- The protocol is **Bedrock 1.26.60**. Servers on another version may refuse the connection.
- Only NetherNet is supported. Servers that speak RakNet alone cannot be joined.
- Creatures are simplified box models. Item art for non-block items is generated.
- Behavior packs can be managed and exported, but RustBedrock does not run their logic.
- OptiFine and Iris packs run as far as their GLSL translates. Geometry and compute stages are
  skipped, so complex packs can look different or lose effects.
- MP4 export needs `ffmpeg` on the `PATH`. Without it, and on Android, frames are saved as PNG files.
- The cosmetic relay is a client for a server you provide; none is included. It is off by default.
- Discord presence needs your own Discord application ID.
- Encrypted server resource packs are not shown.

## Credits

Networking and account services come from
[bedrock-net](https://github.com/cinnabar-mc/bedrock-net),
[bedrock-services](https://github.com/cinnabar-mc/bedrock-services),
[nethernet](https://github.com/cinnabar-mc/nethernet) and
[protocolgen](https://github.com/cinnabar-mc/protocolgen) by the cinnabar-mc project, and
[bedrock-rs](https://github.com/bedrock-crustaceans/bedrock-rs).
