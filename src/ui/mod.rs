//! egui interface.
pub mod chat;
pub mod hud;
pub mod hud_editor;
pub mod ingame;
pub mod main_menu;
pub mod mod_menu;
pub mod replay;
pub mod settings;
pub mod theme;
pub mod touch;

use crate::packs::modrinth::ProjectType;
use crate::net::service::Target;
use crate::replay::exporter::VideoSettings;
use crate::world::leveldb::WorldInfo;
use std::path::PathBuf;

/// Everything a screen can ask the application to do.
#[derive(Clone, Debug)]
pub enum UiAction {
    OpenWorld(Box<WorldInfo>),
    CreateWorld { name: String, seed: String, creative: bool, flat: bool },
    DeleteWorld(PathBuf),
    ExportWorld(Box<WorldInfo>),
    Connect { target: Target, label: String },
    AddServer { name: String, address: String },
    RemoveServer(usize),
    RefreshFriends,
    RefreshFeatured,
    SignIn,
    CancelSignIn,
    SignOut,
    PickFiles,
    TogglePack(String),
    MovePack(String, i32),
    ReloadPacks,
    ExportPack(String),
    ExportAddon(Vec<String>),
    ToggleBehavior { world: PathBuf, pack: String, on: bool },
    Search(String, ProjectType),
    InstallProject(String, ProjectType),
    InstallUrl(String),
    SetShader(Option<String>),
    ShaderOption { name: String, value: String },
    ResetShaderOptions,
    OpenReplay(PathBuf),
    DeleteReplay(PathBuf),
    ExportFile(PathBuf),
    RenderVideo(VideoSettings),
    CancelRender,
    SetSkin(Option<String>),
    SetCape(Option<String>),
    SetSlim(bool),
    AcceptEula,
    CancelDownload,
    SaveProfile(String),
    LoadProfile(String),
    ExportProfile(String),
    ModConfig { id: String, key: String, value: serde_json::Value },
    LoadSchematic(PathBuf),
    SaveSelection { name: String, sponge: bool },
    Resume,
    LeaveGame,
    Respawn,
    Say(String),
    OpenUrl(String),
    Copy(String),
    OpenFolder(&'static str),
    ConfigChanged,
    ToggleRecording,
    Quit,
}
