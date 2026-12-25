//! One game connection: NetherNet handshake, login, resource packs, spawn and play.

use super::service::Target;
use crate::qol::inventory::ItemStack;
use crate::world::block::{BlockRef, registry};
use crate::world::chunk::{self, Chunk, Wire};
use crate::world::events::{EntityState, SkinData, WorldEvent};
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bedrock_client::handshake::{ClientHandshake, HandshakeOptions};
use bedrock_client::spawn::SpawnNegotiation;
use bedrock_client_tokio::connect::http::HttpDialer;
use bedrock_client_tokio::connection::Connection;
use bedrock_client_tokio::handshake::{self, LoginData};
use bedrock_client_tokio::packs::{InBand, acquire};
use bedrock_client_tokio::transport::Transport;
use bedrock_net::BatchLimits;
use bedrock_net::login::OfflineIdentity;
use bedrock_net::messaging::PreparedMessaging;
use bedrock_protocol::enums::*;
use bedrock_protocol::packets::{self, Packet};
use bedrock_protocol::types::*;
use bedrock_protocol::wire::{self, F32LE, Limits, Peer, U8, VarUInt, ZigZag32};
use bedrock_services::minecraft::Minecraft;
use bedrock_services::signaling::websocket::{MessagingSocket, Options, SocketError};
use crossbeam_channel::{Receiver, Sender, unbounded};
use glam::{DVec3, IVec3, Vec2, Vec3};
use nethernet_tokio::signaling::http::probe::HttpProbe;
use nethernet_tokio::{ConnectionConfig, SdpIdentity, SelfSignedIdentity, TokenIdentity, TokenTrust};
use p384::ecdsa::SigningKey;
use p384::elliptic_curve::Generate;
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::mpsc;
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);
const PACKS_TIMEOUT: Duration = Duration::from_secs(900);
/// Player packets carry the eye position.
const EYE: f64 = 1.62;

pub struct JoinRequest {
    pub target: Target,
    /// Used when signed out (LAN and offline-mode servers).
    pub username: String,
    pub device: Uuid,
    pub skin: SkinData,
    pub radius: u32,
    pub pack_dir: PathBuf,
}

/// Player intent for one tick.
#[derive(Clone, Debug, Default)]
pub struct Movement {
    pub pos: DVec3,
    pub delta: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub input: Vec2,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    pub on_ground: bool,
    pub hit_wall: bool,
    pub touch: bool,
}

pub enum Command {
    Move(Movement),
    /// `done` is false while the block is still being broken.
    Break { pos: IVec3, face: IVec3, stage: BreakStage },
    Place { pos: IVec3, face: IVec3, hit: Vec3, slot: usize, from: DVec3, target: BlockRef },
    Attack { id: u64, slot: usize, from: DVec3, hit: DVec3 },
    Swing,
    Select(usize),
    Chat(String),
    Skin(Box<SkinData>),
    Respawn,
    Radius(u32),
    Leave,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BreakStage {
    Start,
    Abort,
    Finish,
}

pub enum Event {
    Status(String),
    World(WorldEvent),
    Joined { pos: DVec3, yaw: f32, pitch: f32, creative: bool, name: String, runtime_id: u64 },
    Teleport { pos: DVec3, yaw: Option<f32>, pitch: Option<f32> },
    Knockback(DVec3),
    Health(f32),
    GameMode(bool),
    Respawned,
    Inventory { slots: Vec<Option<ItemStack>> },
    Slot { slot: usize, item: Option<ItemStack> },
    Title(String),
    Commands(Vec<String>),
    ServerPacks(Vec<PathBuf>),
    Ping(u32),
    /// Name of every incoming packet, for mod hooks.
    Packet(&'static str),
    Transfer { host: String, port: u16 },
    Closed(String),
}

pub struct SessionHandle {
    tx: mpsc::UnboundedSender<Command>,
    pub events: Receiver<Event>,
}
impl std::fmt::Debug for SessionHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionHandle")
    }
}
impl SessionHandle {
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
}
impl Drop for SessionHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Leave);
    }
}

struct Login {
    key: Arc<SigningKey>,
    /// Account token and its expiry; `None` logs in offline.
    token: Option<(String, Instant)>,
    name: String,
    address: String,
}

/// Opens the transport while the account is borrowed, then hands the connection to its own task.
pub async fn connect(mut account: Option<&mut Minecraft>, mut req: JoinRequest) -> Result<SessionHandle> {
    let key = Arc::new(SigningKey::generate());
    let now = SystemTime::now();
    let mut name = req.username.clone();
    let mut token = None;
    let mut xuid = String::new();
    let identity: Arc<dyn SdpIdentity> = match account.as_deref_mut() {
        Some(m) => {
            let auth = m.xbox_authorization().await?;
            name = auth.gamertag().to_string();
            xuid = auth.xuid().to_string();
            let t = m.multiplayer_token(key.verifying_key()).await.context("no multiplayer token")?;
            let left = t.expires_at().duration_since(m.service_time()).context("the multiplayer token already expired")?;
            token = Some((t.as_str().to_string(), Instant::now() + left));
            Arc::new(TokenIdentity::new(key.clone(), t.as_str().to_string(), now)?)
        }
        None => Arc::new(SelfSignedIdentity::from_key(key.clone(), now, Duration::from_secs(3600))?),
    };
    if let Target::Experience(id) = req.target {
        let m = account.as_deref_mut().context("Sign in to join featured servers")?;
        let mut g = m.gatherings().await?;
        let address = g.join_experience(id).await.context("the featured server did not accept the join")?;
        req.target = Target::Peer(Uuid::parse_str(address.target()?.nethernet_id())?);
    }
    let config = ConnectionConfig {
        identity: Some(identity),
        // DTLS is bound to whatever identity answers. Direct addresses are chosen by the user and
        // messaging routes are already authenticated by Xbox, so any well-formed server key is
        // accepted, exactly like the official client.
        server_trust: Some(TokenTrust::Any),
        attempts: 1,
        ..ConnectionConfig::default()
    };
    let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
    let expiry = token.as_ref().map(|t| t.1);
    let (transport, address) = match &req.target {
        Target::Address { host, port } => {
            let probe = HttpProbe::new(reqwest::Client::builder().timeout(CONNECT_TIMEOUT))?;
            let dialer = HttpDialer::new(probe, rand::random::<u64>().to_string());
            let c = dialer
                .connect(host, *port, config, deadline, expiry)
                .await
                .with_context(|| format!("{host}:{port} did not answer over NetherNet"))?;
            let address = c.login_address();
            (c.into_transport(), address)
        }
        Target::Peer(peer) => {
            let m = account.context("Sign in to join friends")?;
            let local = rand::random::<u64>() | 1;
            let request = m.messaging_connection().await?;
            let socket = match MessagingSocket::connect(&request, local, Options::default()).await {
                Ok(s) => s,
                Err(e) => {
                    if e == SocketError::UpgradeStatus(401) {
                        m.reject_messaging(&request);
                    }
                    return Err(e).context("Xbox signaling is unavailable");
                }
            };
            let c = PreparedMessaging::new(socket, local, *peer)?.connect(config, deadline.into_std()).await.context("the host did not accept the connection")?;
            (Transport::from_messaging(c, String::new()), peer.to_string())
        }
        Target::Experience(_) => unreachable!("resolved above"),
    };
    let login = Login { key, token, name, address };
    let (tx, rx) = mpsc::unbounded_channel();
    let (out, events) = unbounded();
    super::runtime().spawn(async move {
        let reason = match run(transport, login, req, xuid, rx, &out).await {
            Ok(r) => r,
            Err(e) => {
                log::warn!("session ended: {e:#}");
                format!("{e:#}")
            }
        };
        let _ = out.send(Event::Closed(reason));
    });
    Ok(SessionHandle { tx, events })
}

const GEOMETRY_WIDE: &str = "geometry.humanoid.custom";
const GEOMETRY_SLIM: &str = "geometry.humanoid.customSlim";

fn resource_patch(slim: bool) -> String {
    format!("{{\"geometry\":{{\"default\":\"{}\"}}}}", if slim { GEOMETRY_SLIM } else { GEOMETRY_WIDE })
}

/// Client data claims sent with Login.
fn claims(req: &JoinRequest, login: &Login, nonce: &str) -> Result<Box<RawValue>> {
    let s = &req.skin;
    let id = crate::util::sha256_hex(&s.rgba);
    let (cw, ch, cape) = s.cape.as_ref().map_or((0, 0, String::new()), |(w, h, d)| (*w, *h, STANDARD.encode(d)));
    let data = bedrock_auth::ClientData {
        client_random_id: rand::random::<u32>().into(),
        nonce: nonce.into(),
        current_input_mode: if cfg!(target_os = "android") { 2 } else { 1 },
        default_input_mode: if cfg!(target_os = "android") { 2 } else { 1 },
        device_model: "RustBedrock".into(),
        device_os: if cfg!(target_os = "android") { 1 } else { 7 },
        platform_type: if cfg!(target_os = "android") { 1 } else { 2 },
        device_id: req.device.simple().to_string(),
        game_version: bedrock_protocol::GAME_VERSION.into(),
        language_code: "en_US".into(),
        self_signed_id: req.device.to_string(),
        server_address: login.address.clone(),
        skin_data: STANDARD.encode(&s.rgba),
        skin_image_width: s.width as i32,
        skin_image_height: s.height as i32,
        skin_id: format!("{}.{}", &id[..32], if s.slim { "customSlim" } else { "custom" }),
        cape_id: if cape.is_empty() { String::new() } else { crate::util::sha256_hex(cape.as_bytes())[..32].to_string() },
        cape_data: cape,
        cape_image_width: cw as i32,
        cape_image_height: ch as i32,
        skin_geometry: STANDARD.encode("null"),
        skin_geometry_version: STANDARD.encode("0.0.0"),
        skin_resource_patch: STANDARD.encode(resource_patch(s.slim)),
        skin_colour: "#0".into(),
        arm_size: if s.slim { "slim" } else { "wide" }.into(),
        third_party_name: login.name.clone(),
        max_view_distance: 64,
        memory_tier: 4,
        ..bedrock_auth::ClientData::default()
    };
    Ok(RawValue::from_string(serde_json::to_string(&data)?)?)
}

async fn run(transport: Transport, login: Login, req: JoinRequest, xuid: String, rx: mpsc::UnboundedReceiver<Command>, out: &Sender<Event>) -> Result<String> {
    let status = |s: &str| {
        let _ = out.send(Event::Status(s.into()));
    };
    let limits = BatchLimits::default();
    let mut conn = Connection::new(transport, limits, Limits::receiving_from(Peer::Server), limits.max_decoded_bytes);
    let handshake_client = ClientHandshake::new(login.key.clone(), HandshakeOptions { max_login_bytes: limits.max_decoded_bytes, ..Default::default() })?;
    status("Logging in...");
    let offer = tokio::time::timeout(CONNECT_TIMEOUT, async {
        let (ready, _) = handshake::settings(&mut conn, handshake_client, &mut |_| {}).await?;
        let claims = claims(&req, &login, conn.transport().nonce())?;
        let data = match &login.token {
            Some((token, deadline)) => LoginData::Authenticated { token, claims: &claims, deadline: *deadline },
            None => LoginData::Offline {
                identity: OfflineIdentity {
                    display_name: &login.name,
                    identity: &Uuid::new_v4().to_string(),
                    xuid: "",
                    playfab_id: "",
                    playfab_title_id: "",
                },
                claims: &claims,
                now: SystemTime::now(),
            },
        };
        anyhow::Ok(handshake::login(&mut conn, ready, data, &mut |_| {}).await?)
    })
    .await
    .context("the server did not finish the login in time")??;

    if let Some(offer) = offer {
        status("Downloading server resource packs...");
        let packs = tokio::time::timeout(PACKS_TIMEOUT, acquire(&mut conn, offer, &mut InBand, &mut |_| {})).await.context("resource pack download timed out")??;
        let mut files = Vec::new();
        for a in packs.handoff.into_archives() {
            if !a.content_key.expose().is_empty() {
                log::info!("server pack {} is encrypted and is not displayed", a.pack_id);
                continue;
            }
            let file = req.pack_dir.join(format!("{}.zip", a.pack_id.simple()));
            std::fs::create_dir_all(&req.pack_dir)?;
            std::fs::write(&file, &a.archive)?;
            files.push(file);
        }
        if !files.is_empty() {
            let _ = out.send(Event::ServerPacks(files));
        }
    }

    status("Loading world...");
    let radius = req.radius.clamp(4, 64);
    let mut spawn = SpawnNegotiation::new(packets::RequestChunkRadius { chunk_radius: ZigZag32(radius as i32), max_chunk_radius: U8(64) })?;
    let mut game = Game::new(out.clone(), login.name.clone(), xuid);
    let mut backlog = Vec::new();
    let ready = tokio::time::timeout(CONNECT_TIMEOUT * 2, async {
        loop {
            let (_, packet) = conn.next_packet().await?;
            let u = spawn.receive(packet)?;
            if let Some(r) = u.request_radius {
                send(&mut conn, r.into()).await?;
            }
            if let Some(s) = u.startup {
                game.start(&s.start_game, &s.item_registry);
                for p in backlog.drain(..) {
                    if let Some(reason) = game.packet(p, &mut conn).await? {
                        bail!(reason);
                    }
                }
            }
            if let Some(p) = u.deferred {
                // World data needs StartGame first (block ID scheme, dimension).
                if game.started || matches!(*p, Packet::Disconnect(_) | Packet::Transfer(_)) {
                    if let Some(reason) = game.packet(*p, &mut conn).await? {
                        bail!(reason);
                    }
                } else {
                    backlog.push(*p);
                }
            }
            if let Some(r) = u.ready {
                return anyhow::Ok(r);
            }
        }
    })
    .await
    .context("the server never spawned the player")??;
    send(&mut conn, ready.finish_loading().into()).await?;
    game.play(&mut conn, rx).await
}

async fn send(conn: &mut Connection, p: Packet) -> Result<()> {
    conn.send_packet(&p, Peer::Client, 0, 0).await?;
    Ok(())
}

fn block_pos(p: IVec3) -> BlockPos {
    BlockPos { x: ZigZag32(p.x), y: ZigZag32(p.y), z: ZigZag32(p.z) }
}
fn face_index(n: IVec3) -> i32 {
    match (n.x, n.y, n.z) {
        (0, -1, 0) => 0,
        (0, 1, 0) => 1,
        (0, 0, -1) => 2,
        (0, 0, 1) => 3,
        (-1, 0, 0) => 4,
        _ => 5,
    }
}
fn angle(b: u8) -> f32 {
    f32::from(b) * 360.0 / 256.0
}

struct Game {
    out: Sender<Event>,
    name: String,
    xuid: String,
    started: bool,
    hashed: bool,
    dimension: i32,
    runtime_id: u64,
    unique_id: i64,
    tick: u64,
    items: HashMap<i16, String>,
    slots: Vec<NetworkItemStackDescriptorSerializedData>,
    selected: usize,
    /// Unique id -> runtime id; removals use the former, everything else the latter.
    actors: HashMap<i64, u64>,
    entities: HashMap<u64, EntityState>,
    uuids: HashMap<Uuid, i64>,
    pending_columns: HashMap<(i32, i32), Chunk>,
    actions: Vec<PlayerBlockActionData>,
    last: Movement,
    was: (bool, bool, bool),
    teleported: bool,
    unknown_blocks: u32,
}

impl Game {
    fn new(out: Sender<Event>, name: String, xuid: String) -> Self {
        Self {
            out,
            name,
            xuid,
            started: false,
            hashed: true,
            dimension: 0,
            runtime_id: 0,
            unique_id: 0,
            tick: 0,
            items: HashMap::new(),
            slots: vec![],
            selected: 0,
            actors: HashMap::new(),
            entities: HashMap::new(),
            uuids: HashMap::new(),
            pending_columns: HashMap::new(),
            actions: vec![],
            last: Movement::default(),
            was: (false, false, false),
            teleported: false,
            unknown_blocks: 0,
        }
    }

    fn emit(&self, e: Event) {
        let _ = self.out.send(e);
    }
    fn world(&self, e: WorldEvent) {
        self.emit(Event::World(e));
    }

    fn start(&mut self, s: &packets::StartGame, items: &packets::ItemRegistry) {
        self.started = true;
        self.hashed = s.block_network_ids_are_hashes;
        self.runtime_id = s.runtime_id.0;
        self.unique_id = s.entity_id.0;
        self.tick = s.level_current_time.0;
        self.dimension = s.settings.spawn_settings.dimension.0;
        self.items = items.item_data.iter().map(|i| (i.item_id.0, i.item_name.to_string_lossy().into_owned())).collect();
        if !registry().has_vanilla() {
            self.emit(Event::World(WorldEvent::Chat { sender: String::new(), message: "§eVanilla block data is not installed, so most blocks will be invisible. Download it from the main menu.".into() }));
        } else if !self.hashed {
            self.emit(Event::World(WorldEvent::Chat { sender: String::new(), message: "§eThis server uses sequential block IDs; some blocks may look wrong.".into() }));
        }
        for b in &s.block_properties {
            // Custom blocks: register the default state so its hash resolves.
            crate::world::block::registry_mut().intern(&b.block_name.to_string_lossy(), Default::default());
        }
        self.world(WorldEvent::Reset { dimension: self.dimension, seed: s.settings.seed.0, time: 0 });
        let pos = s.position.as_dvec3() - DVec3::Y * EYE;
        self.last.pos = pos;
        self.emit(Event::Joined {
            pos,
            yaw: s.rotation.y,
            pitch: s.rotation.x,
            creative: s.game_type == LevelGameType::Creative || (s.game_type == LevelGameType::Default && s.settings.game_type == LevelGameType::Creative),
            name: s.level_name.to_string_lossy().into_owned(),
            runtime_id: self.runtime_id,
        });
    }

    async fn play(&mut self, conn: &mut Connection, mut rx: mpsc::UnboundedReceiver<Command>) -> Result<String> {
        let mut ping = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                r = conn.next_packet() => {
                    let (_, p) = match r {
                        Ok(p) => p,
                        Err(e) => bail!("Connection lost: {e}"),
                    };
                    if let Some(reason) = self.packet(p, conn).await? {
                        return Ok(reason);
                    }
                }
                c = rx.recv() => match c {
                    None | Some(Command::Leave) => {
                        let _ = tokio::time::timeout(Duration::from_secs(3), conn.transport_mut().finish_close()).await;
                        return Ok("Disconnected".into());
                    }
                    Some(c) => self.command(c, conn).await?,
                },
                _ = ping.tick() => {
                    if let Some(ms) = conn.transport().observe_rtt().and_then(|r| r.get()) {
                        self.emit(Event::Ping(ms.as_millis() as u32));
                    }
                }
            }
        }
    }

    fn item(&self, d: &NetworkItemStackDescriptorSerializedData) -> Option<ItemStack> {
        if d.id.0 == 0 || d.stack_size.0 == 0 {
            return None;
        }
        let name = self.items.get(&d.id.0).cloned().unwrap_or_else(|| format!("item:{}", d.id.0));
        Some(ItemStack { name, count: d.stack_size.0.min(255) as u8, damage: None })
    }

    fn block(&mut self, id: u32) -> Option<BlockRef> {
        let reg = registry();
        let found = reg.from_network(id, self.hashed).map(|b| reg.def(b).to_ref());
        if found.is_none() {
            self.unknown_blocks += 1;
            if self.unknown_blocks == 1 {
                log::warn!("unknown block network id {id}");
            }
        }
        found
    }

    fn spawn_entity(&mut self, unique: i64, state: EntityState) {
        self.actors.insert(unique, state.id);
        self.entities.insert(state.id, state.clone());
        self.world(WorldEvent::EntitySpawn(state));
    }

    fn move_entity(&mut self, id: u64, pos: Option<DVec3>, yaw: Option<f32>, pitch: Option<f32>, head: Option<f32>, on_ground: bool) {
        let Some(e) = self.entities.get_mut(&id) else { return };
        e.pos = pos.unwrap_or(e.pos);
        e.yaw = yaw.unwrap_or(e.yaw);
        e.pitch = pitch.unwrap_or(e.pitch);
        e.head_yaw = head.unwrap_or(e.head_yaw);
        let e = WorldEvent::EntityMove { id, pos: e.pos, yaw: e.yaw, pitch: e.pitch, head_yaw: e.head_yaw, on_ground };
        self.world(e);
    }

    /// Handles one packet; returns the reason when the session is over.
    async fn packet(&mut self, p: Packet, conn: &mut Connection) -> Result<Option<String>> {
        self.emit(Event::Packet(packet_name(&p)));
        match p {
            Packet::LevelChunk(c) => self.level_chunk(*c, conn).await?,
            Packet::SubChunk(s) => self.sub_chunks(s),
            Packet::UpdateBlock(b) if b.layer.0 == 0 => {
                let pos = IVec3::new(b.block_position.x.0, b.block_position.y.0, b.block_position.z.0);
                if let Some(block) = self.block(b.block_runtime_id.0) {
                    self.world(WorldEvent::Block { pos, block });
                }
            }
            Packet::UpdateSubChunkBlocks(u) => {
                for c in u.blocks_changed.blocks_changed_standards {
                    let pos = IVec3::new(c.pos.x.0, c.pos.y.0, c.pos.z.0);
                    if let Some(block) = self.block(c.runtime_id.0) {
                        self.world(WorldEvent::Block { pos, block });
                    }
                }
            }
            Packet::AddPlayer(a) => {
                let state = EntityState {
                    id: a.target_runtime_id.0,
                    kind: "minecraft:player".into(),
                    uuid: Some(a.uuid),
                    name: a.player_name.to_string_lossy().into_owned(),
                    pos: a.position.as_dvec3(),
                    yaw: a.rotation.y,
                    pitch: a.rotation.x,
                    head_yaw: a.y_head_rotation.0,
                };
                let unique = self.uuids.get(&a.uuid).copied().unwrap_or(a.target_runtime_id.0 as i64);
                self.spawn_entity(unique, state);
            }
            Packet::AddActor(a) => {
                let state = EntityState {
                    id: a.target_runtime_id.0,
                    kind: a.actor_type.to_string_lossy().into_owned(),
                    uuid: None,
                    name: String::new(),
                    pos: a.position.as_dvec3(),
                    yaw: a.y_body_rotation.0,
                    pitch: a.rotation.x,
                    head_yaw: a.y_head_rotation.0,
                };
                self.spawn_entity(a.target_actor_id.0, state);
            }
            Packet::AddItemActor(a) => {
                let name = self.item(&a.item).map(|i| i.name).unwrap_or_default();
                let state = EntityState { id: a.target_runtime_id.0, kind: "minecraft:item".into(), uuid: None, name, pos: a.position.as_dvec3(), yaw: 0.0, pitch: 0.0, head_yaw: 0.0 };
                self.spawn_entity(a.target_actor_id.0, state);
            }
            Packet::RemoveActor(r) => {
                if let Some(id) = self.actors.remove(&r.target_actor_id.0) {
                    self.entities.remove(&id);
                    self.world(WorldEvent::EntityRemove { id });
                }
            }
            Packet::MoveActorAbsolute(m) => {
                let d = m.move_data;
                let id = d.actor_runtime_id.0;
                let eye = if self.entities.get(&id).is_some_and(|e| e.kind == "minecraft:player") { EYE } else { 0.0 };
                let (yaw, pitch, head) = (angle(d.rotation_y.0), angle(d.rotation_x.0), angle(d.rotation_y_head.0));
                self.move_entity(id, Some(d.position.as_dvec3() - DVec3::Y * eye), Some(yaw), Some(crate::util::wrap_degrees(pitch)), Some(head), d.header.0 & 1 == 1);
            }
            Packet::MoveActorDelta(m) => {
                let d = m.move_data;
                let id = d.actor_runtime_id.0;
                let Some(e) = self.entities.get(&id) else { return Ok(None) };
                let eye = if e.kind == "minecraft:player" { EYE } else { 0.0 };
                let pos = DVec3::new(
                    d.new_position_x.map_or(e.pos.x, |v| v.0.into()),
                    d.new_position_y.map_or(e.pos.y, |v| f64::from(v.0) - eye),
                    d.new_position_z.map_or(e.pos.z, |v| v.0.into()),
                );
                let a = |v: Option<wire::I8>| v.map(|v| angle(v.0 as u8));
                self.move_entity(id, Some(pos), a(d.rotation_y), a(d.rotation_x).map(crate::util::wrap_degrees), a(d.rotation_y_head), d.is_on_ground);
            }
            Packet::MovePlayer(m) => {
                let pos = m.position.as_dvec3() - DVec3::Y * EYE;
                if m.player_runtime_id.0 == self.runtime_id {
                    self.teleported = true;
                    self.emit(Event::Teleport { pos, yaw: Some(m.rotation.y), pitch: Some(m.rotation.x) });
                } else {
                    self.move_entity(m.player_runtime_id.0, Some(pos), Some(m.rotation.y), Some(m.rotation.x), Some(m.y_head_rotation.0), m.on_ground);
                }
            }
            Packet::CorrectPlayerMovePrediction(c) if c.prediction_type == RewindType::Player => {
                self.emit(Event::Teleport { pos: c.pos.as_dvec3() - DVec3::Y * EYE, yaw: None, pitch: None });
            }
            Packet::SetActorMotion(m) if m.target_runtime_id.0 == self.runtime_id => self.emit(Event::Knockback(m.motion.as_dvec3())),
            Packet::ActorEvent(e) => {
                let id = e.target_runtime_id.0;
                match e.event_id {
                    ActorEventType::Hurt => self.world(WorldEvent::EntityHurt { id }),
                    ActorEventType::Death if id != self.runtime_id => self.world(WorldEvent::EntityHurt { id }),
                    _ => {}
                }
            }
            Packet::Animate(a) if a.action == AnimateAction::Swing => self.world(WorldEvent::EntitySwing { id: a.target_actor_runtime_id.0 }),
            Packet::PlayerList(l) => {
                for e in l.entries {
                    match e {
                        PlayerListData::AddEntry { uuid, actor_unique_id, player_name, serialized_skin, .. } => {
                            self.uuids.insert(uuid, actor_unique_id.0);
                            let s = &serialized_skin;
                            let skin = skin_data(
                                (s.image_data.width.0, s.image_data.height.0, &s.image_data.image_bytes),
                                (s.cape_image_data.width.0, s.cape_image_data.height.0, &s.cape_image_data.image_bytes),
                                s.arm_size == PersonaArmSizeType::Slim,
                            );
                            self.world(WorldEvent::PlayerInfo { uuid, name: player_name.to_string_lossy().into_owned(), skin });
                        }
                        PlayerListData::RemoveEntry { uuid, .. } => {
                            self.uuids.remove(&uuid);
                            self.world(WorldEvent::PlayerGone { uuid });
                        }
                    }
                }
            }
            Packet::PlayerSkin(s) => {
                let k = &s.serialized_skin;
                let skin = skin_data(
                    (k.image_data.width.0, k.image_data.height.0, &k.image_data.image_bytes),
                    (k.cape_image_data.width.0, k.cape_image_data.height.0, &k.cape_image_data.image_bytes),
                    k.arm_size == SkinArmSize::Slim,
                );
                let name = self.entities.values().find(|e| e.uuid == Some(s.uuid)).map(|e| e.name.clone()).unwrap_or_default();
                self.world(WorldEvent::PlayerInfo { uuid: s.uuid, name, skin });
            }
            Packet::Text(t) => self.text(t),
            Packet::SetTitle(t) if matches!(t.title_type, TitleType::Title | TitleType::Subtitle | TitleType::Actionbar) => {
                self.emit(Event::Title(t.title_text.to_string_lossy().into_owned()));
            }
            Packet::SetTime(t) => self.world(WorldEvent::Time(t.time.0.into())),
            Packet::LevelEvent(e) => match e.event_id.0 {
                3001 => self.world(WorldEvent::Weather { rain: 1.0 }),
                3003 => self.world(WorldEvent::Weather { rain: 0.0 }),
                _ => {}
            },
            Packet::SetDisplayObjective(o) if o.display_slot_name == "sidebar" => {
                self.world(WorldEvent::Objective { name: o.objective_name.to_string_lossy().into_owned(), title: o.objective_display_name.to_string_lossy().into_owned() });
            }
            Packet::RemoveObjective(_) => self.world(WorldEvent::Objective { name: String::new(), title: String::new() }),
            Packet::SetScore(s) => {
                for i in s.score_info {
                    self.score(i);
                }
            }
            Packet::MobEffect(e) if e.target_runtime_id.0 == self.runtime_id => {
                let ticks = if e.event_id == MobEffectEvent::Remove { 0 } else { e.effect_duration_ticks.0 };
                self.world(WorldEvent::Effect { id: e.effect_id.0, amplifier: e.effect_amplifier.0, ticks });
            }
            Packet::UpdateAttributes(a) if a.target_runtime_id.0 == self.runtime_id => {
                if let Some(h) = a.attribute_list.iter().find(|a| a.name == "minecraft:health") {
                    self.emit(Event::Health(h.current_value.0));
                }
            }
            Packet::SetPlayerGameType(g) => self.emit(Event::GameMode(g.player_game_type == LevelGameType::Creative)),
            Packet::Respawn(r) if r.state == PlayerRespawnState::ReadyToSpawn => {
                self.emit(Event::Teleport { pos: r.position.as_dvec3() - DVec3::Y * EYE, yaw: None, pitch: None });
                self.emit(Event::Respawned);
            }
            Packet::InventoryContent(c) if c.container_id.0 == 0 => {
                self.slots = c.slots;
                let slots = self.slots.iter().map(|s| self.item(s)).collect();
                self.emit(Event::Inventory { slots });
            }
            Packet::InventorySlot(s) if s.container_id.0 == 0 => {
                let i = s.slot.0 as usize;
                if i < 256 {
                    if self.slots.len() <= i {
                        self.slots.resize(i + 1, Default::default());
                    }
                    let item = self.item(&s.item);
                    self.slots[i] = s.item;
                    self.emit(Event::Slot { slot: i, item });
                }
            }
            Packet::AvailableCommands(c) => {
                self.emit(Event::Commands(c.commands.iter().map(|c| c.name.to_string_lossy().into_owned()).collect()));
            }
            Packet::CommandOutput(o) => {
                for m in o.output.output_messages {
                    let params: Vec<String> = m.parameters.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                    self.world(WorldEvent::Chat { sender: String::new(), message: translate(&m.message_id.to_string_lossy(), &params) });
                }
            }
            Packet::NetworkStackLatency(n) if n.is_from_server => {
                send(conn, packets::NetworkStackLatency { creation_time: n.creation_time, is_from_server: false }.into()).await?;
            }
            Packet::ChangeDimension(c) => {
                self.dimension = c.dimension_id.0;
                self.entities.clear();
                self.actors.clear();
                self.pending_columns.clear();
                self.world(WorldEvent::Reset { dimension: self.dimension, seed: 0, time: 0 });
                self.emit(Event::Teleport { pos: c.position.as_dvec3() - DVec3::Y * EYE, yaw: None, pitch: None });
                let action = packets::PlayerAction { player_runtime_id: ActorRuntimeID(self.runtime_id), action: PlayerActionType::ChangeDimensionAck, ..Default::default() };
                send(conn, action.into()).await?;
            }
            Packet::Transfer(t) => {
                self.emit(Event::Transfer { host: t.server_address.to_string_lossy().into_owned(), port: t.server_port.0 });
                return Ok(Some("Transferring to another server...".into()));
            }
            Packet::Disconnect(d) => {
                return Ok(Some(match d.messages {
                    DisconnectMessages::DisconnectPacketMessages { message, .. } if !message.is_empty() => translate(&message.to_string_lossy(), &[]),
                    _ => format!("Disconnected by the server ({:?})", d.reason),
                }));
            }
            _ => {}
        }
        Ok(None)
    }

    fn first_section(&self) -> i32 {
        if self.dimension == 0 { crate::world::MIN_Y >> 4 } else { 0 }
    }
    fn section_count(&self) -> i32 {
        match self.dimension {
            0 => 24,
            1 => 8,
            _ => 16,
        }
    }

    async fn level_chunk(&mut self, c: packets::LevelChunk, conn: &mut Connection) -> Result<()> {
        let (x, z) = (c.chunk_position.x.0, c.chunk_position.z.0);
        if c.dimension_id.0 != self.dimension || c.is_client_biome_update {
            return Ok(());
        }
        // Two sentinel counts mean "request the sub-chunks yourself".
        let requested = match c.sub_chunks_count.0 {
            u32::MAX => Some(self.section_count()),
            0xffff_fffe => Some(c.client_request_sub_chunk_limit.map_or(self.section_count(), |l| l.0 + 1).clamp(0, self.section_count())),
            _ => None,
        };
        let Some(count) = requested else {
            match chunk::read_level_chunk(x, z, c.sub_chunks_count.0 as usize, &c.serialized_chunk_data, self.hashed, self.first_section()) {
                Ok(chunk) => self.world(WorldEvent::Chunk(Arc::new(chunk))),
                Err(e) => log::warn!("chunk {x},{z}: {e:#}"),
            }
            return Ok(());
        };
        let mut chunk = Chunk::empty(x, z);
        if let Err(e) = chunk::read_biomes(&mut Cursor::new(&c.serialized_chunk_data[..]), true, &mut chunk) {
            log::debug!("chunk {x},{z} biomes: {e:#}");
        }
        self.world(WorldEvent::Chunk(Arc::new(chunk)));
        let first = self.first_section();
        let request = packets::SubChunkRequest {
            dimension_type: DimensionType(self.dimension),
            center_pos: SubChunkPos { subchunk_position_x: wire::I32LE(x), subchunk_position_y: wire::I32LE(first), subchunk_position_z: wire::I32LE(z) },
            sub_chunk_position_offset_list: (0..count)
                .map(|y| SubChunkPosOffset { subchunk_offset_x: wire::I8(0), subchunk_offset_y: wire::I8(y as i8), subchunk_offset_z: wire::I8(0) })
                .collect(),
        };
        send(conn, request.into()).await
    }

    fn sub_chunks(&mut self, s: packets::SubChunk) {
        if s.dimension_type.0 != self.dimension {
            return;
        }
        for d in s.sub_chunk_data {
            let o = &d.sub_chunk_pos_offset;
            let x = s.center_pos.subchunk_position_x.0 + i32::from(o.subchunk_offset_x.0);
            let y = s.center_pos.subchunk_position_y.0 + i32::from(o.subchunk_offset_y.0);
            let z = s.center_pos.subchunk_position_z.0 + i32::from(o.subchunk_offset_z.0);
            if d.sub_chunk_request_result != SubChunkRequestResult::Success {
                continue;
            }
            let Some(bytes) = d.serialized_sub_chunk else { continue };
            match chunk::read_subchunk(&mut Cursor::new(&bytes[..]), Wire::Network { hashed: self.hashed }) {
                Ok((section, _)) => self.world(WorldEvent::Section { x, y, z, section: Some(section) }),
                Err(e) => log::warn!("sub-chunk {x},{y},{z}: {e:#}"),
            }
        }
    }

    fn text(&self, t: packets::Text) {
        let (kind, sender, message, params) = match t.body {
            TextData::MessageOnly { message_type, message } => (message_type, String::new(), message, vec![]),
            TextData::AuthorAndMessage { message_type, player_name, message } => (message_type, player_name.to_string_lossy().into_owned(), message, vec![]),
            TextData::MessageAndParams { message_type, message, parameter_list } => (message_type, String::new(), message, parameter_list),
        };
        let params: Vec<String> = params.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let raw = message.to_string_lossy();
        let message = if t.localize || !params.is_empty() || raw.starts_with('%') { translate(&raw, &params) } else { raw.into_owned() };
        match kind {
            TextPacketType::Tip | TextPacketType::Popup | TextPacketType::JukeboxPopup => self.emit(Event::Title(message)),
            _ => self.world(WorldEvent::Chat { sender, message }),
        }
    }

    fn score(&self, i: SetScoreInfoItem) {
        let (id, objective, score, name) = match i {
            SetScoreInfoItem::RemoveScore { scoreboard_id, objective_name, .. } => {
                let o = objective_name.map(|o| o.to_string_lossy().into_owned()).unwrap_or_default();
                self.world(WorldEvent::Score { objective: o, id: scoreboard_id.0, name: String::new(), score: None });
                return;
            }
            SetScoreInfoItem::ChangeFakePlayerScore { scoreboard_id, objective_name, score_value, fake_player_name, .. } => {
                (scoreboard_id, objective_name, score_value, fake_player_name.to_string_lossy().into_owned())
            }
            SetScoreInfoItem::ChangePlayerScore { scoreboard_id, objective_name, score_value, player_unique_id, .. } => {
                (scoreboard_id, objective_name, score_value, self.actor_name(player_unique_id.0))
            }
            SetScoreInfoItem::ChangeEntityScore { scoreboard_id, objective_name, score_value, actor_id, .. } => (scoreboard_id, objective_name, score_value, self.actor_name(actor_id.0)),
        };
        self.world(WorldEvent::Score { objective: objective.to_string_lossy().into_owned(), id: id.0, name, score: Some(score.0) });
    }

    fn actor_name(&self, unique: i64) -> String {
        if unique == self.unique_id {
            return self.name.clone();
        }
        self.actors.get(&unique).and_then(|id| self.entities.get(id)).map(|e| e.name.clone()).unwrap_or_default()
    }

    fn held(&self, slot: usize) -> NetworkItemStackDescriptorSerializedData {
        self.slots.get(slot).cloned().unwrap_or_default()
    }

    async fn command(&mut self, c: Command, conn: &mut Connection) -> Result<()> {
        match c {
            Command::Move(m) => self.movement(m, conn).await?,
            Command::Break { pos, face, stage } => {
                let mut push = |a| self.actions.push(PlayerBlockActionData { player_action_type: a, position: block_pos(pos), facing: ZigZag32(face_index(face)) });
                match stage {
                    BreakStage::Start => push(PlayerActionType::StartDestroyBlock),
                    BreakStage::Abort => push(PlayerActionType::AbortDestroyBlock),
                    BreakStage::Finish => {
                        push(PlayerActionType::StopDestroyBlock);
                        push(PlayerActionType::PredictDestroyBlock);
                    }
                }
            }
            Command::Place { pos, face, hit, slot, from, target } => {
                let target = {
                    let id = target.id();
                    registry().to_network(id, self.hashed)
                };
                let use_item = ItemUseInventoryTransaction {
                    action_type: ItemUseInventoryTransactionActionType::Place,
                    trigger_type: ItemUseInventoryTransactionTriggerType::PlayerInput,
                    position: block_pos(pos),
                    face: U8(face_index(face) as u8),
                    slot: ZigZag32(slot as i32),
                    item: self.held(slot),
                    from_position: (from + DVec3::Y * EYE).as_vec3(),
                    click_position: hit,
                    target_block_id: VarUInt(target),
                    client_interact_prediction: ItemUseInventoryTransactionPredictedResult::Success,
                    ..Default::default()
                };
                send(conn, packets::InventoryTransaction { transaction: InventoryTransactionPacketData::ItemUseInventoryTransaction(Box::new(use_item)), ..default_transaction() }.into()).await?;
            }
            Command::Attack { id, slot, from, hit } => {
                let t = InventoryTransactionPacketData::ItemUseOnActorInventoryTransaction {
                    actions: Default::default(),
                    runtime_id: ActorRuntimeID(id),
                    action_type: ItemUseOnActorInventoryTransactionActionType::Attack,
                    slot: ZigZag32(slot as i32),
                    hand: HandSlot::Mainhand,
                    item: self.held(slot),
                    from_position: (from + DVec3::Y * EYE).as_vec3(),
                    hit_position: hit.as_vec3(),
                };
                send(conn, packets::InventoryTransaction { transaction: t, ..default_transaction() }.into()).await?;
            }
            Command::Swing => {
                send(conn, packets::Animate { action: AnimateAction::Swing, target_actor_runtime_id: ActorRuntimeID(self.runtime_id), ..Default::default() }.into()).await?;
            }
            Command::Select(slot) => {
                self.selected = slot;
                let p = packets::MobEquipment { target_runtime_id: ActorRuntimeID(self.runtime_id), item: self.held(slot), slot: U8(slot as u8), selected_slot: U8(slot as u8), container_id: U8(0) };
                send(conn, p.into()).await?;
            }
            Command::Chat(text) => {
                let p: Packet = if text.starts_with('/') {
                    packets::CommandRequest {
                        command: text.as_str().into(),
                        origin: CommandOriginData { type_: "player".into(), uuid: Uuid::new_v4(), request_id: Default::default(), player_id: wire::I64LE(0) },
                        is_internal: false,
                        version: "latest".into(),
                    }
                    .into()
                } else {
                    packets::Text {
                        localize: false,
                        body: TextData::AuthorAndMessage { message_type: TextPacketType::Chat, player_name: self.name.as_str().into(), message: text.as_str().into() },
                        sender_xuid: self.xuid.as_str().into(),
                        platform_id: Default::default(),
                        filtered_message: None,
                    }
                    .into()
                };
                send(conn, p).await?;
            }
            Command::Skin(s) => {
                let uuid = self.uuids.iter().find(|(_, u)| **u == self.unique_id).map(|(u, _)| *u).unwrap_or_default();
                send(conn, packets::PlayerSkin { uuid, serialized_skin: serialized(&s), ..Default::default() }.into()).await?;
            }
            Command::Respawn => {
                let p = packets::Respawn { position: Vec3::ZERO, state: PlayerRespawnState::ClientReadyToSpawn, player_runtime_id: ActorRuntimeID(self.runtime_id) };
                send(conn, p.into()).await?;
                let p = packets::PlayerAction { player_runtime_id: ActorRuntimeID(self.runtime_id), action: PlayerActionType::Respawn, ..Default::default() };
                send(conn, p.into()).await?;
            }
            Command::Radius(r) => {
                send(conn, packets::RequestChunkRadius { chunk_radius: ZigZag32(r as i32), max_chunk_radius: U8(64) }.into()).await?;
            }
            Command::Leave => {}
        }
        Ok(())
    }

    async fn movement(&mut self, m: Movement, conn: &mut Connection) -> Result<()> {
        self.tick += 1;
        let mut d = vec![InputData::BlockBreakingDelayEnabled];
        let mut on = |c: bool, i: InputData| {
            if c {
                d.push(i);
            }
        };
        on(m.input.y > 0.0, InputData::Up);
        on(m.input.y < 0.0, InputData::Down);
        // Bedrock's strafe axis points left.
        on(m.input.x < 0.0, InputData::Left);
        on(m.input.x > 0.0, InputData::Right);
        on(m.jump, InputData::Jumping);
        on(m.jump, InputData::JumpDown);
        on(m.jump, InputData::JumpCurrentRaw);
        on(m.jump, InputData::WantUp);
        on(m.jump && !self.was.0, InputData::StartJumping);
        on(m.jump && !self.was.0, InputData::JumpPressedRaw);
        on(!m.jump && self.was.0, InputData::JumpReleasedRaw);
        on(m.sneak, InputData::Sneaking);
        on(m.sneak, InputData::SneakDown);
        on(m.sneak, InputData::SneakCurrentRaw);
        on(m.sneak && !self.was.1, InputData::StartSneaking);
        on(m.sneak && !self.was.1, InputData::SneakPressedRaw);
        on(!m.sneak && self.was.1, InputData::StopSneaking);
        on(!m.sneak && self.was.1, InputData::SneakReleasedRaw);
        on(m.sprint, InputData::Sprinting);
        on(m.sprint, InputData::SprintDown);
        on(m.sprint && !self.was.2, InputData::StartSprinting);
        on(!m.sprint && self.was.2, InputData::StopSprinting);
        on(m.on_ground, InputData::VerticalCollision);
        on(m.hit_wall, InputData::HorizontalCollision);
        on(std::mem::take(&mut self.teleported), InputData::HandledTeleport);
        on(!self.actions.is_empty(), InputData::PerformBlockActions);
        self.was = (m.jump, m.sneak, m.sprint);
        let input = Vec2::new(-m.input.x, m.input.y);
        let dir = crate::util::look_dir(m.yaw, m.pitch);
        let p = packets::PlayerAuthInput {
            player_rotation: Vec2::new(m.pitch, m.yaw),
            position: (m.pos + DVec3::Y * EYE).as_vec3(),
            move_vector: input,
            player_head_rotation: F32LE(m.yaw),
            input_data: d,
            input_mode: if m.touch { InputMode::Touch } else { InputMode::Mouse },
            play_mode: ClientPlayMode::Screen,
            new_interaction_model: if m.touch { NewInteractionModel::Touch } else { NewInteractionModel::Crosshair },
            interact_rotation: Vec2::new(m.pitch, m.yaw),
            client_tick: PlayerInputTick(self.tick),
            pos_delta: m.delta.as_vec3(),
            item_use_transaction: None,
            item_stack_request: None,
            player_block_actions: (!self.actions.is_empty()).then(|| std::mem::take(&mut self.actions)),
            vehicle_rotation: None,
            client_predicted_vehicle: None,
            analog_move_vector: input,
            camera_orientation: dir,
            raw_move_vector: input,
        };
        self.last = m;
        send(conn, p.into()).await
    }
}

fn default_transaction() -> packets::InventoryTransaction {
    packets::InventoryTransaction { legacy_request_id: ItemStackLegacyRequestID(0), legacy_set_item_slots: None, transaction: InventoryTransactionPacketData::NormalTransactionData { actions: Default::default() } }
}

/// Accepts only sizes the renderer supports; others fall back to the default look.
fn skin_data(skin: (u32, u32, &[u8]), cape: (u32, u32, &[u8]), slim: bool) -> Option<SkinData> {
    let (w, h, px) = skin;
    let square = matches!((w, h), (64, 32) | (64, 64) | (128, 128) | (256, 256));
    if !square || px.len() != (w * h * 4) as usize {
        return None;
    }
    let (cw, ch, cd) = cape;
    let cape = (cw > 0 && ch > 0 && cw <= 512 && ch <= 512 && cd.len() == (cw * ch * 4) as usize).then(|| (cw, ch, cd.to_vec()));
    Some(SkinData { width: w, height: h, rgba: px.to_vec(), slim, cape })
}

fn serialized(s: &SkinData) -> SerializedSkin {
    let image = |w: u32, h: u32, d: &[u8]| SerializedSkinImage { width: wire::U32LE(w), height: wire::U32LE(h), image_bytes: d.to_vec().into() };
    let id = format!("{}.{}", &crate::util::sha256_hex(&s.rgba)[..32], if s.slim { "customSlim" } else { "custom" });
    SerializedSkin {
        full_id: format!("{id}{}", Uuid::new_v4().simple()).into(),
        id: id.into(),
        resource_patch: resource_patch(s.slim).into(),
        image_data: image(s.width, s.height, &s.rgba),
        cape_image_data: s.cape.as_ref().map(|(w, h, d)| image(*w, *h, d)).unwrap_or_default(),
        cape_id: s.cape.as_ref().map(|(_, _, d)| crate::util::sha256_hex(d)[..32].to_string()).unwrap_or_default().into(),
        geometry_data: "null".into(),
        geometry_data_min_engine_version: "0.0.0".into(),
        arm_size: if s.slim { SkinArmSize::Slim } else { SkinArmSize::Wide },
        is_primary_user: true,
        trusted_skin_flag: "true".into(),
        ..Default::default()
    }
}

/// Fills `%s` / `%1$s` placeholders and translates the handful of keys servers send constantly.
fn translate(key: &str, params: &[String]) -> String {
    let bare = key.trim_start_matches('%');
    let pattern = match bare {
        "multiplayer.player.joined" => "§e%s joined the game",
        "multiplayer.player.left" => "§e%s left the game",
        "disconnectionScreen.noReason" => "You were disconnected",
        "disconnectionScreen.notAllowed" => "You are not invited to play on this server",
        "disconnectionScreen.serverFull" => "The server is full",
        "disconnectionScreen.outdatedClient" => "This server needs a newer client",
        "disconnectionScreen.outdatedServer" => "This server runs an older version",
        "disconnectionScreen.loggedinOtherLocation" => "You logged in from another location",
        "disconnectionScreen.notAuthenticated" => "This server requires a Microsoft account",
        "commands.generic.unknown" => "§cUnknown command: %s",
        "commands.generic.permission" => "§cYou do not have permission to use this command",
        k => k,
    };
    let mut out = String::new();
    let mut next = 0;
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let digits: String = std::iter::from_fn(|| it.next_if(char::is_ascii_digit)).collect();
        if !digits.is_empty() && it.next_if_eq(&'$').is_some() {
            it.next();
            out.push_str(digits.parse::<usize>().ok().and_then(|n| params.get(n.wrapping_sub(1))).map_or("", String::as_str));
        } else if digits.is_empty() && it.next_if(|c| matches!(c, 's' | 'd')).is_some() {
            out.push_str(params.get(next).map_or("", String::as_str));
            next += 1;
        } else {
            out.push('%');
            out.push_str(&digits);
        }
    }
    if pattern == bare && !params.is_empty() && !pattern.contains('%') {
        out = format!("{out} {}", params.join(" "));
    }
    out
}

fn packet_name(p: &Packet) -> &'static str {
    match p {
        Packet::LevelChunk(_) => "LevelChunk",
        Packet::SubChunk(_) => "SubChunk",
        Packet::UpdateBlock(_) => "UpdateBlock",
        Packet::AddPlayer(_) => "AddPlayer",
        Packet::AddActor(_) => "AddActor",
        Packet::RemoveActor(_) => "RemoveActor",
        Packet::MovePlayer(_) => "MovePlayer",
        Packet::Text(_) => "Text",
        Packet::SetTime(_) => "SetTime",
        Packet::ActorEvent(_) => "ActorEvent",
        Packet::UpdateAttributes(_) => "UpdateAttributes",
        Packet::InventoryContent(_) => "InventoryContent",
        Packet::InventorySlot(_) => "InventorySlot",
        Packet::PlayerList(_) => "PlayerList",
        Packet::SetTitle(_) => "SetTitle",
        Packet::SetScore(_) => "SetScore",
        Packet::Disconnect(_) => "Disconnect",
        _ => "Other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations() {
        assert_eq!(translate("%multiplayer.player.joined", &["Ada".into()]), "§eAda joined the game");
        assert_eq!(translate("x %2$s-%1$s 5%", &["a".into(), "b".into()]), "x b-a 5%");
        assert_eq!(translate("custom.key", &["a".into()]), "custom.key a");
    }

    #[test]
    fn hostile_skins_are_rejected() {
        assert!(skin_data((64, 64, &[0; 10]), (0, 0, &[]), false).is_none());
        assert!(skin_data((9999, 9999, &[]), (0, 0, &[]), false).is_none());
        let s = skin_data((64, 64, &vec![1; 64 * 64 * 4]), (64, 32, &[1, 2]), true).unwrap();
        assert!(s.cape.is_none() && s.slim);
    }
}
