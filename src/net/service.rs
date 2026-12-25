//! The account task: Microsoft / Xbox sign-in, entitlement check, friends, featured servers and
//! opening game connections. One task owns the credentials so they are never refreshed twice.

use super::session::{self, JoinRequest, SessionHandle};
use crate::storage::paths::write_atomic;
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bedrock_services::minecraft::gatherings::SearchFilter;
use bedrock_services::minecraft::{Config, Minecraft, SERVICE_CONFIG_ID};
use bedrock_services::oauth::{MicrosoftAuth, Poll};
use bedrock_services::xbox::social::{PeopleList, ProfileDetail};
use bedrock_services::xbox::{self, Checkpoint};
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::SystemTime;
use tokio::sync::mpsc;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Where to connect.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// NetherNet over HTTP signaling to a server address.
    Address { host: String, port: u16 },
    /// A friend's world or service-hosted server, through Xbox messaging.
    Peer(Uuid),
    /// A featured experience; the service assigns a server.
    Experience(Uuid),
}

#[derive(Clone, Debug, Default)]
pub struct Friend {
    pub xuid: String,
    pub gamertag: String,
    pub online: bool,
    pub presence: String,
    /// Joinable world, if one is advertised.
    pub world: Option<FriendWorld>,
}
#[derive(Clone, Debug)]
pub struct FriendWorld {
    pub name: String,
    pub host: String,
    pub members: String,
    pub peer: Uuid,
}

#[derive(Clone, Debug)]
pub struct Featured {
    pub title: String,
    pub description: String,
    pub target: Target,
    pub players: Option<i64>,
}

pub enum Request {
    Restore,
    SignIn,
    CancelSignIn,
    SignOut,
    Friends,
    Featured,
    Connect(Box<JoinRequest>),
}

#[derive(Debug)]
pub enum Event {
    Busy(&'static str),
    Code { uri: String, code: String },
    SignedIn { gamertag: String, xuid: String },
    /// `None` after a plain sign-out or when nothing was saved.
    SignedOut(Option<String>),
    /// The account must finish creating its Xbox profile at this address first.
    ProfileNeeded(String),
    Friends(Result<Vec<Friend>, String>),
    Featured(Result<Vec<Featured>, String>),
    Session(Result<SessionHandle, String>),
}

pub struct Service {
    tx: mpsc::UnboundedSender<Request>,
    pub events: Receiver<Event>,
}

impl Service {
    pub fn start(cache: PathBuf, device: Uuid) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let (out, events) = unbounded();
        super::runtime().spawn(Task { cache, device, out, minecraft: None, identity: None }.run(rx));
        Self { tx, events }
    }
    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

/// `auth_cache.json`. The checkpoint holds a refresh token, so it is encrypted with DPAPI on
/// Windows and readable only by its owner elsewhere.
#[derive(Serialize, Deserialize)]
struct Cache {
    version: u32,
    gamertag: String,
    xuid: String,
    protection: String,
    checkpoint: String,
    /// Set once Microsoft confirmed that this account owns Minecraft.
    #[serde(default)]
    entitled: bool,
}

#[derive(Clone)]
struct Identity {
    gamertag: String,
    xuid: String,
    entitled: bool,
}

struct Task {
    cache: PathBuf,
    device: Uuid,
    out: Sender<Event>,
    minecraft: Option<Minecraft>,
    identity: Option<Identity>,
}

#[derive(Debug, PartialEq)]
enum License {
    Owned,
    NotOwned,
}

fn service_error(e: &bedrock_services::Error) -> String {
    use bedrock_services::Error as E;
    match e {
        E::DeviceCodeExpired => "The sign-in code expired. Please try again.".into(),
        E::AuthorizationDeclined => "Sign-in was declined.".into(),
        E::SignInRequired => "Your saved sign-in expired. Please sign in again.".into(),
        E::Http(_) => "Microsoft services cannot be reached. Check your internet connection.".into(),
        e => format!("Sign-in failed: {e}"),
    }
}

impl Task {
    fn emit(&self, e: Event) {
        let _ = self.out.send(e);
    }

    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Request>) {
        while let Some(r) = rx.recv().await {
            match r {
                Request::Restore => self.restore().await,
                Request::SignIn => self.sign_in(&mut rx).await,
                Request::CancelSignIn => {}
                Request::SignOut => {
                    self.minecraft = None;
                    self.identity = None;
                    let _ = std::fs::remove_file(&self.cache);
                    self.emit(Event::SignedOut(None));
                }
                Request::Friends => {
                    let r = self.friends().await.map_err(|e| format!("{e:#}"));
                    self.emit(Event::Friends(r));
                    self.save();
                }
                Request::Featured => {
                    let r = self.featured().await.map_err(|e| format!("{e:#}"));
                    self.emit(Event::Featured(r));
                    self.save();
                }
                Request::Connect(j) => {
                    let r = session::connect(self.minecraft.as_mut(), *j).await.map_err(|e| format!("{e:#}"));
                    self.emit(Event::Session(r));
                    self.save();
                }
            }
        }
    }

    fn service_config(&self) -> Config {
        Config::desktop(bedrock_protocol::GAME_VERSION, bedrock_protocol::PROTOCOL_VERSION as u32, self.device)
    }

    async fn restore(&mut self) {
        let Ok(bytes) = std::fs::read(&self.cache) else {
            self.emit(Event::SignedOut(None));
            return;
        };
        let load = || -> Result<(Cache, Minecraft)> {
            let c: Cache = serde_json::from_slice(&bytes)?;
            let raw = protect::open(&c.protection, STANDARD.decode(&c.checkpoint)?)?;
            let account = MicrosoftAuth::new(xbox::Config::default())?.restore_account(Checkpoint::from_bytes(Zeroizing::new(raw))?)?;
            Ok((c, Minecraft::new(account, self.service_config())?))
        };
        match load() {
            Ok((c, m)) => {
                self.emit(Event::Busy("Restoring your sign-in..."));
                self.minecraft = Some(m);
                self.verify(c.entitled).await;
            }
            Err(e) => {
                log::warn!("saved sign-in is unusable: {e:#}");
                self.emit(Event::SignedOut(Some("Your saved sign-in could not be read. Please sign in again.".into())));
            }
        }
    }

    async fn sign_in(&mut self, rx: &mut mpsc::UnboundedReceiver<Request>) {
        self.emit(Event::Busy("Contacting Microsoft..."));
        let r = async {
            let mut auth = MicrosoftAuth::new(xbox::Config::default())?;
            let mut attempt = auth.start(SystemTime::now()).await?;
            let _ = self.out.send(Event::Code { uri: attempt.verification_uri().to_string(), code: attempt.user_code().to_string() });
            loop {
                let wait = attempt.next_poll().duration_since(SystemTime::now()).unwrap_or_default();
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    r = rx.recv() => match r {
                        Some(Request::CancelSignIn | Request::SignOut) | None => return Ok(None),
                        _ => continue,
                    },
                }
                if let Poll::Authorized(c) = auth.poll(&mut attempt, SystemTime::now()).await? {
                    return Ok(Some(auth.into_account(c)?));
                }
            }
        };
        match r.await {
            Ok(None) => self.emit(Event::SignedOut(None)),
            Ok(Some(account)) => match Minecraft::new(account, self.service_config()) {
                Ok(m) => {
                    self.minecraft = Some(m);
                    self.emit(Event::Busy("Checking your Minecraft license..."));
                    self.verify(false).await;
                }
                Err(e) => self.emit(Event::SignedOut(Some(service_error(&e)))),
            },
            Err(e) => {
                let e: bedrock_services::Error = e;
                self.emit(Event::SignedOut(Some(service_error(&e))));
            }
        }
    }

    /// Xbox Live -> XSTS -> Minecraft services, then the license. A definite "not owned" always
    /// blocks; an unreachable license service is tolerated only for accounts verified before.
    async fn verify(&mut self, known: bool) {
        let Some(m) = self.minecraft.as_mut() else { return };
        let result = async {
            let auth = m.xbox_authorization().await?;
            let id = (auth.gamertag().to_string(), auth.xuid().to_string());
            m.authorize().await?;
            Ok::<_, bedrock_services::Error>(id)
        }
        .await;
        let (gamertag, xuid) = match result {
            Ok(id) => id,
            Err(bedrock_services::Error::AccountCreationRequired(c)) => {
                self.save();
                self.emit(Event::ProfileNeeded(c.signup_url().into()));
                return;
            }
            Err(e) => {
                if matches!(e, bedrock_services::Error::SignInRequired) {
                    let _ = std::fs::remove_file(&self.cache);
                    self.minecraft = None;
                }
                self.emit(Event::SignedOut(Some(service_error(&e))));
                return;
            }
        };
        let entitled = match self.license().await {
            Ok(License::Owned) => true,
            Ok(License::NotOwned) => {
                self.minecraft = None;
                let _ = std::fs::remove_file(&self.cache);
                self.emit(Event::SignedOut(Some(format!("{gamertag} does not own Minecraft: Bedrock Edition. Buy it in the Microsoft Store, then sign in again."))));
                return;
            }
            Err(e) => {
                log::warn!("license check: {e:#}");
                if !known {
                    self.emit(Event::SignedOut(Some("Your Minecraft license could not be checked. Please try again in a moment.".into())));
                    return;
                }
                true
            }
        };
        self.identity = Some(Identity { gamertag: gamertag.clone(), xuid: xuid.clone(), entitled });
        self.save();
        self.emit(Event::SignedIn { gamertag, xuid });
    }

    async fn license(&mut self) -> Result<License> {
        #[derive(Deserialize)]
        struct Login {
            access_token: String,
        }
        #[derive(Deserialize)]
        struct Licenses {
            items: Vec<Item>,
        }
        #[derive(Deserialize)]
        struct Item {
            name: String,
        }
        const API: &str = "https://api.minecraftservices.com";
        // The license API has its own XSTS audience; borrow the account for one token.
        let m = self.minecraft.take().context("not signed in")?;
        let mut account = m.into_account();
        let token = account.authorize("rp://api.minecraftservices.com/").await;
        self.minecraft = Some(Minecraft::new(account, self.service_config())?);
        let header = token?.header_value()?;
        let login: Login = super::http()
            .post(format!("{API}/authentication/login_with_xbox"))
            .json(&serde_json::json!({ "identityToken": header.to_str()? }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let l: Licenses = super::http()
            .get(format!("{API}/entitlements/license"))
            .query(&[("requestId", Uuid::new_v4().to_string())])
            .bearer_auth(&login.access_token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(if l.items.iter().any(|i| owns_bedrock(&i.name)) { License::Owned } else { License::NotOwned })
    }

    /// Persists rotated credentials. Runs after every operation that may have refreshed them.
    fn save(&self) {
        let (Some(m), Some(id)) = (&self.minecraft, &self.identity) else { return };
        let run = || -> Result<()> {
            let cp = m.checkpoint()?;
            let (protection, data) = protect::seal(cp.as_bytes())?;
            let c = Cache {
                version: 1,
                gamertag: id.gamertag.clone(),
                xuid: id.xuid.clone(),
                protection: protection.into(),
                checkpoint: STANDARD.encode(data),
                entitled: id.entitled,
            };
            write_private(&self.cache, &serde_json::to_vec_pretty(&c)?)
        };
        if let Err(e) = run() {
            log::warn!("sign-in was not saved: {e:#}");
        }
    }

    async fn friends(&mut self) -> Result<Vec<Friend>> {
        let m = self.minecraft.as_mut().context("Sign in to see your friends")?;
        let people = m.social().people(PeopleList::Friends, ProfileDetail::Full).await?;
        let mut out: Vec<Friend> = people
            .iter()
            .map(|p| Friend {
                xuid: p.xuid.clone(),
                gamertag: p.modern_gamertag.clone().unwrap_or_else(|| p.gamertag.clone()),
                online: p.is_online(),
                presence: p.presence_text.clone().unwrap_or_default(),
                world: None,
            })
            .collect();
        let online: Vec<&str> = people.iter().filter(|p| p.is_online()).map(|p| p.xuid.as_str()).collect();
        if !online.is_empty() {
            match m.social().activities(SERVICE_CONFIG_ID, &online).await {
                Ok(list) => {
                    for a in list {
                        let Some(world) = a.custom_properties.as_ref().and_then(friend_world) else { continue };
                        if let Some(f) = out.iter_mut().find(|f| Some(f.xuid.as_str()) == a.owner_xuid.as_deref()) {
                            f.world = Some(world);
                        }
                    }
                }
                Err(e) => log::warn!("friend activities: {e}"),
            }
        }
        out.sort_by_key(|f| (f.world.is_none(), !f.online, f.gamertag.to_lowercase()));
        Ok(out)
    }

    async fn featured(&mut self) -> Result<Vec<Featured>> {
        let m = self.minecraft.as_mut().context("Sign in to see featured servers")?;
        let mut g = m.gatherings().await?;
        let page = g.search_items(&SearchFilter { count: Some(50), ..Default::default() }).await?;
        let counts = g.player_counts().await.unwrap_or_default();
        let text = |t: &std::collections::BTreeMap<String, String>| t.get("en-US").or_else(|| t.get("NEUTRAL")).or_else(|| t.values().next()).cloned().unwrap_or_default();
        let mut out = Vec::new();
        for item in page.items.iter().filter(|i| !i.hidden) {
            let Ok(p) = item.properties() else { continue };
            let experience = Uuid::parse_str(&p.experience_id).ok().filter(|u| !u.is_nil());
            let target = match experience {
                Some(id) => Target::Experience(id),
                None if !p.host.is_empty() => Target::Address { host: p.host.clone(), port: if p.port == 0 { crate::cli::DEFAULT_PORT } else { p.port } },
                None => continue,
            };
            let players = experience.and_then(|e| counts.iter().find(|c| c.experience_id == e)).and_then(|c| c.player_count).filter(|c| *c >= 0);
            out.push(Featured { title: text(&item.title), description: text(&item.description), target, players });
        }
        Ok(out)
    }
}

fn owns_bedrock(item: &str) -> bool {
    item.contains("minecraft_bedrock") || item.contains("game_pass")
}

/// Reads the world advertised in a friend's multiplayer activity.
fn friend_world(p: &serde_json::Value) -> Option<FriendWorld> {
    let text = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    // Property names differ in case between client versions.
    let field = |o: &serde_json::Value, names: &[&str]| names.iter().find_map(|n| o.get(*n)?.as_str().map(str::to_string));
    let peer = p
        .get("SupportedConnections")?
        .as_array()?
        .iter()
        .filter_map(|c| field(c, &["PmsgId", "pmsgId", "NetherNetId"]))
        .find_map(|id| Uuid::parse_str(&id).ok())
        .filter(|u| !u.is_nil())?;
    let n = |k: &str| p.get(k).and_then(serde_json::Value::as_i64);
    Some(FriendWorld {
        name: text("worldName"),
        host: text("hostName"),
        members: match (n("MemberCount"), n("MaxMemberCount")) {
            (Some(a), Some(b)) => format!("{a}/{b}"),
            _ => String::new(),
        },
        peer,
    })
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(data)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}
#[cfg(not(unix))]
fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    Ok(write_atomic(path, data)?)
}
#[cfg(unix)]
const _: fn(&std::path::Path, &[u8]) -> std::io::Result<()> = write_atomic;

/// At-rest protection of the saved credentials.
mod protect {
    use super::*;

    #[cfg(windows)]
    pub fn seal(data: &[u8]) -> Result<(&'static str, Vec<u8>)> {
        Ok(("dpapi", crate::platform::dpapi(data, true)?))
    }
    #[cfg(not(windows))]
    pub fn seal(data: &[u8]) -> Result<(&'static str, Vec<u8>)> {
        Ok(("file-permissions", data.to_vec()))
    }

    pub fn open(kind: &str, data: Vec<u8>) -> Result<Vec<u8>> {
        match kind {
            #[cfg(windows)]
            "dpapi" => crate::platform::dpapi(&data, false),
            #[cfg(not(windows))]
            "file-permissions" => Ok(data),
            k => bail!("credentials were saved with {k}, which this system cannot open"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_parsing() {
        let v = serde_json::json!({
            "worldName": "Base", "hostName": "Ada", "MemberCount": 2, "MaxMemberCount": 8,
            "SupportedConnections": [
                { "ConnectionType": 3, "NetherNetId": 12345 },
                { "ConnectionType": 7, "NetherNetId": "x", "PmsgId": "6f9619ff-8b86-d011-b42d-00c04fc964ff" }
            ]
        });
        let w = friend_world(&v).unwrap();
        assert_eq!((w.name.as_str(), w.members.as_str()), ("Base", "2/8"));
        assert!(friend_world(&serde_json::json!({ "SupportedConnections": [] })).is_none());
        assert!(owns_bedrock("game_minecraft_bedrock") && !owns_bedrock("game_minecraft"));
    }

    #[cfg(unix)]
    #[test]
    fn cache_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("auth_cache.json");
        write_private(&p, b"{}").unwrap();
        write_private(&p, b"{}").unwrap();
        assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
