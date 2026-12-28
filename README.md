# Skyline

> NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
> Skyline is an independent client compatible with Minecraft: Bedrock Edition. Minecraft is a
> trademark of Microsoft Corporation; its code and assets belong to Mojang and Microsoft under the
> [Minecraft EULA](https://www.minecraft.net/eula).

> [!WARNING]
> Skyline is a non-vanilla client and still in development. Its movement and combat may not yet
> match the official client exactly, so server anticheats may flag you and some servers may ban
> you. Play on servers at your own risk.

A Minecraft: Bedrock Edition client written in Rust, for Windows and Android. It is a fork of
[Cinnabar](https://github.com/cinnabar-mc/cinnabar).

## Download

Builds are on this repository's [Releases page](../../releases), when one has been published.

- **Windows:** run the installer. It is not signed, so Windows may warn you.
- **Android (arm64):** open the APK and allow installing from your browser.

You need your own copy of Minecraft: sign in with Microsoft on first launch. Skyline ships no
Minecraft files; it downloads Mojang's public resource pack after you accept the Minecraft EULA.

## Features

| Feature | How to use it |
| --- | --- |
| **HUD modules** | Press **K** in a world, or **Mods** on touch screens. |
| **Schematics** | Litematica-style ghost blocks and Easy Place, described below. |
| **Shader packs** | Turn them on in Video settings. |
| **1.12 PvP feel** | Bedrock 1.12-style combat visuals; other animations are a Video setting. |
| **Live resource packs** | Add, remove or reorder packs without leaving the world. |
| **Multiple accounts** | Sign in with several Microsoft accounts and switch in the launcher. |
| **Custom skins** | See [docs/custom-skins.md](docs/custom-skins.md). |
| **Mods** *(preview)* | See [the mod guide](docs/modding/src/appendix/paired-mods.md). |

## Gallery

| Main menu | Dressing room |
| --- | --- |
| ![Main menu](docs/gallery/main-menu.jpg) | ![Dressing room](docs/gallery/dressing-room.jpg) |

| HUD modules | Schematic preview |
| --- | --- |
| ![HUD modules](docs/gallery/hud-modules.jpg) | ![Schematic preview](docs/gallery/schematic-preview.jpg) |

| Replays | Replay viewer |
| --- | --- |
| ![Replays](docs/gallery/replays.jpg) | ![Replay viewer](docs/gallery/replay-viewer.jpg) |

| Shaders in a server lobby | Android |
| --- | --- |
| ![Shaders in a server lobby](docs/gallery/shaders-lobby.jpg) | ![Android](docs/gallery/android-village.jpg) |

![Sunset on Android](docs/gallery/android-sunset.jpg)

## Build from source

```sh
make play
```

This fetches the vanilla assets, builds the Go core and opens the launcher. Sign in with the
Microsoft device code; the token stays in `.local/auth/`, so never share or commit it. Use
`make play PROFILE=release` for an optimised build, and `make help` for every target.

On Debian/Ubuntu, install `libwayland-dev` and `libudev-dev` first.

### Options and links

| Option | Effect |
| --- | --- |
| `--server <host> [--port <port>]` | Join a server on start |
| `--username <name>` | Name for servers without Xbox sign-in |
| `--profile <name>` | Keep separate settings, worlds and accounts under this name |
| `--minecraft-dir <folder>` | Read an existing Minecraft installation from this folder |

`minecraft://connect?serverUrl=<host>&serverPort=<port>` links also join a server. The Windows
installer, the Linux desktop entry and the Android app offer to open them. On Android a link only
works while the client is closed.

### Schematics

Put `.litematic` or `.schem` files in the `schematics` folder of your user data directory, then type
`.schem help` in chat. These lines stay on your computer. The hologram marks each block near you:

| Colour | Meaning |
| --- | --- |
| Blue | Missing |
| Red | Another block |
| Orange | The right block, turned or set wrongly |
| Purple | In the way of air |
| Green | Done |

### Debug shortcuts

Hold **F3** and press **Q** for the list. Besides chunk borders, chunk reload and reports, **B** shows
hitboxes, **T** reloads the shader pack and **N** switches between creative and spectator, if the
server lets you.

### Replays

On desktop, open **Replays** from the main menu and turn on **Background recording**. While you
play, press **F10** or choose **Save last 30 seconds** in the game menu. Saved clips appear in
**Replays**, where **Open** starts the offline editor in its own window. A clip needs the game
assets it was recorded with.

The editor has a timeline, playback speed, a recorded, free or keyframed camera, time of day,
rain, the selected shader pack and video export. Keyboard shortcuts:

| Key | Action |
| --- | --- |
| Space | Play or pause |
| Left / Right, Home / End | Seek one second (stopping at intervening keyframes while paused) or jump to an endpoint |
| [ / ] | Change speed from ¼× to 2× |
| F, P | Switch the free camera or the camera path on or off |
| WASD, Q / E, drag the scene | Move, descend / ascend, look |
| K, Delete | Set or remove a camera keyframe at the playhead |
| T, R, G | Adjust time of day and rain, toggle the shader pack |
| V / Shift+V | Export a landscape / vertical MP4 at the current playback speed and camera mode |
| H | Hide or show the interface, which never appears in exported video |

A clip holds up to 30 seconds of camera movement and a nearby terrain snapshot from the moment
it was saved, with base block artwork. Coordinates are relative, and chat, player names and
other session data are excluded. Camera keyframes last for the current editing session.

Export uses an FFmpeg with the `libx264` encoder on `PATH` and saves a silent 30 fps H.264 video
in the `replays` directory, at 1280×720 or 720×1280. Export in free camera mode holds the
current shot. `cinnabar --replay <file.cnbrreplay>` opens a clip directly, and
`--replay-export landscape` or `--replay-export portrait` exports its recorded view and exits.

## How it works

```text
cinnabar (Rust, Bevy/wgpu)  ── local socket ──  bedrock-core (Go)
                                                        └─ NetherNet ─ servers, Realms and friend worlds
```

The Rust client owns everything you see and play. The Go core owns Xbox sign-in, encryption and
the network transports. The target game version is pinned in `assets/bedrock-target.json`.

Built on these libraries:

| Library | Used for |
| --- | --- |
| [protocolgen](https://github.com/cinnabar-mc/protocolgen) | Generates the Bedrock packet codec vendored in `crates/protocol/vendor`. |
| [Axolotl Stack](https://github.com/axolotl-stack/axolotl-stack) | Jolyne (client session library), whose raw packet entries and spawn sequence `crates/protocol` adapts. MIT; see `THIRD_PARTY_NOTICES.md`. |
| [gophertunnel](https://github.com/Sandertv/gophertunnel) | Bedrock login, encryption, resource packs and the packet relay. |
| [go-nethernet](https://github.com/df-mc/go-nethernet) | WebRTC transport for servers, Realms and friend worlds. |
| [go-xsapi](https://github.com/df-mc/go-xsapi) | Xbox Live identity, friends, presence and signaling. |
| [go-playfab](https://github.com/df-mc/go-playfab) | PlayFab sign-in and the menu catalog (featured servers). |
| [dragonfly](https://github.com/df-mc/dragonfly) | Checkout-only server and mod development tools in `tools/localserver`; player worlds use BDS. |

Crate-by-crate layout: [docs/architecture/workspace.md](docs/architecture/workspace.md).
Benchmarks: [docs/benchmarks.md](docs/benchmarks.md).
Roadmap: [docs/roadmap.md](docs/roadmap.md). Change history: [CHANGELOG.md](CHANGELOG.md).

## Contributing

Contributor rules are in [AGENTS.md](AGENTS.md) and [docs/agents/](docs/agents/).

## Credits and license

Skyline is based on [Cinnabar](https://github.com/cinnabar-mc/cinnabar) by its authors.

[PolyForm Noncommercial 1.0.0](LICENSE). Contact the maintainers of Cinnabar for a commercial
license of their code. Third-party code and assets keep their own licenses; see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
