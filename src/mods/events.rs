//! Fabric-style events delivered to WASM mods.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Hook {
    /// `ClientTickEvents.START_CLIENT_TICK`
    StartClientTick = 0,
    /// `ClientTickEvents.END_CLIENT_TICK`
    EndClientTick = 1,
    /// `WorldRenderEvents.AFTER_ENTITIES`
    AfterEntities = 2,
    /// `WorldRenderEvents.LAST`
    RenderLast = 3,
    /// `HudRenderCallback`
    HudRender = 4,
    /// `AttackEntityCallback` (cancellable)
    AttackEntity = 5,
    /// `UseBlockCallback` (cancellable)
    UseBlock = 6,
    /// `ClientPacketEvents.PRE_RECEIVE` (cancellable)
    PreReceive = 7,
    /// `ClientPacketEvents.PRE_SEND` (cancellable)
    PreSend = 8,
    /// `ClientReceiveMessageEvents.CHAT` (cancellable)
    Chat = 9,
}

impl Hook {
    pub fn cancellable(self) -> bool {
        matches!(self, Self::AttackEntity | Self::UseBlock | Self::PreReceive | Self::PreSend | Self::Chat)
    }
}

/// JSON payload passed to `on_event`; absent fields do not apply to that hook.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Payload<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<[i32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packet: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<f32>,
}
