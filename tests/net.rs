//! Joins a real in-process NetherNet server: HTTP signaling, DTLS/SCTP, offline login, resource
//! pack negotiation, spawn, a chunk and chat in both directions.

use bedrock_client::server::session::{ServerPackEvent, ServerPackSnapshot, ServerSpawnEvent, ServerWorld};
use bedrock_client::server::{OfflinePolicy, ServerHandshake, ServerHandshakeOptions, ServerLoginEvent, ServerSettingsEvent};
use bedrock_client_tokio::server::AcceptingConnection;
use bedrock_net::login::{LoginError, OfflineLogin};
use bedrock_protocol::packets::{self, Packet};
use bedrock_protocol::types::{ActorRuntimeID, ChunkPos};
use bedrock_protocol::wire::{Peer, Str, VarUInt, ZigZag32};
use nethernet_tokio::{ConnectionConfig, HttpServerConfig, HttpSignalingServer, NetherServer, SelfSignedIdentity, TokenTrust};
use p384::ecdsa::SigningKey;
use p384::elliptic_curve::Generate;
use rustbedrock::net::service::Target;
use rustbedrock::net::session::{Command, Event, JoinRequest, connect};
use rustbedrock::world::block::{network_hash, registry_mut};
use rustbedrock::world::events::WorldEvent;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const LIMIT: Duration = Duration::from_secs(40);

fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

async fn send(wire: &mut AcceptingConnection, list: Vec<Packet>) {
    for p in list {
        wire.connection_mut().send_packet(&p, Peer::Server, 0, 0).await.unwrap();
    }
}

/// One stone layer at the bottom of the world, using hashed block IDs.
fn chunk() -> Packet {
    let mut data = vec![9, 1, 0xfc, 1]; // version 9, one storage, Y section -4, one-entry palette
    let id = network_hash("minecraft:stone", &Default::default());
    // Palette entries are zigzag varints.
    let mut v = ((id as i32) << 1) as u32 ^ ((id as i32) >> 31) as u32;
    while v >= 0x80 {
        data.push(v as u8 | 0x80);
        v >>= 7;
    }
    data.push(v as u8);
    packets::LevelChunk {
        chunk_position: ChunkPos { x: ZigZag32(0), z: ZigZag32(0) },
        sub_chunks_count: VarUInt(1),
        serialized_chunk_data: data.into(),
        ..Default::default()
    }
    .into()
}

/// Accepts one player and returns the chat line they sent.
async fn serve(mut listener: NetherServer, key: Arc<SigningKey>) -> String {
    let policy = OfflinePolicy::new(|_: &str| Ok::<(), LoginError>(()));
    let deadline = now() + LIMIT;
    let accepted = listener.accept().await.unwrap();
    // The transport proof is checked by `from_nether`; its handshake is swapped for the offline one.
    let (mut wire, _) = AcceptingConnection::from_nether(accepted, key.clone(), ServerHandshakeOptions::default(), 1 << 20, deadline).await.unwrap();
    let mut shake = ServerHandshake::<OfflineLogin>::new_offline(key, None, ServerHandshakeOptions::default(), deadline, now()).unwrap();
    let mut login = loop {
        let p = wire.receive(deadline).await.unwrap();
        match shake.receive(p, &policy, now(), SystemTime::now()).unwrap() {
            ServerSettingsEvent::Settings(s) => {
                send(&mut wire, vec![s.packet().clone().into()]).await;
                wire.compression_flushed(s.compression()).unwrap();
                break s.flushed(now()).unwrap();
            }
            ServerSettingsEvent::Unhandled { handshake, .. } => shake = handshake,
            ServerSettingsEvent::Refused(p) => panic!("refused: {p:?}"),
        }
    };
    let verified = loop {
        let p = wire.receive(deadline).await.unwrap();
        match login.receive(p, &policy, now(), SystemTime::now()).unwrap() {
            ServerLoginEvent::Verified(v) => break v,
            ServerLoginEvent::Unhandled { login: l, .. } => login = l,
        }
    };
    let approved = verified.authorize(|_| Ok::<_, std::io::Error>(())).unwrap();
    let ready = approved.accept(&policy, now(), SystemTime::now()).unwrap();
    let empty = ServerPackSnapshot { offer: Default::default(), stack: Default::default(), contents: vec![] };
    let (mut packs, first) = ready.start_packs(empty, Default::default(), &policy, now(), SystemTime::now()).unwrap();
    send(&mut wire, first).await;
    let world = loop {
        let p = wire.receive(deadline).await.unwrap();
        match packs.receive(p, now()).unwrap() {
            ServerPackEvent::Send { session, packets } => {
                send(&mut wire, packets).await;
                packs = session;
            }
            ServerPackEvent::WorldReady(w) => break w,
            ServerPackEvent::Unhandled { session, .. } => packs = session,
            _ => panic!("no pack data was offered"),
        }
    };
    let start = packets::StartGame { runtime_id: ActorRuntimeID(42), block_network_ids_are_hashes: true, level_name: Str::from("Test world"), ..Default::default() };
    let world_data = ServerWorld { start_game: Box::new(start), items: Default::default(), creative: Default::default(), max_chunk_radius: 8, initial_chunk_radius: None };
    let (mut spawning, first) = world.start_world(world_data, &policy, now(), SystemTime::now()).unwrap();
    send(&mut wire, first).await;
    loop {
        let p = wire.receive(deadline).await.unwrap();
        match spawning.receive(p, now()).unwrap() {
            ServerSpawnEvent::Send { session, packets } => {
                send(&mut wire, packets).await;
                spawning = session;
            }
            ServerSpawnEvent::Initialized(_) => break,
            ServerSpawnEvent::Unhandled { session, .. } => spawning = session,
        }
    }
    send(&mut wire, vec![chunk()]).await;
    let line = loop {
        if let Packet::Text(t) = wire.receive(deadline).await.unwrap() {
            send(&mut wire, vec![t.clone().into()]).await;
            break format!("{:?}", t.body);
        }
    };
    // Hold the connection until the client leaves.
    while wire.receive(deadline).await.is_ok() {}
    line
}

#[test]
fn joins_and_plays_over_nethernet() {
    let _ = env_logger::builder().is_test(true).try_init();
    registry_mut().intern("minecraft:stone", Default::default());
    rustbedrock::net::runtime().block_on(async {
        tokio::time::timeout(LIMIT, async {
            let key = Arc::new(SigningKey::generate());
            let mut config = HttpServerConfig { network_id: "1234".into(), ..Default::default() };
            config.signaler.token_trust = Some(TokenTrust::Any);
            let signaling = HttpSignalingServer::bind("127.0.0.1:0".parse().unwrap(), config).await.unwrap();
            let port = signaling.local_addr().port();
            let identity = SelfSignedIdentity::from_key(key.clone(), SystemTime::now(), LIMIT).unwrap();
            let listener = NetherServer::bind_with(signaling, ConnectionConfig { identity: Some(Arc::new(identity)), ..Default::default() }).await.unwrap();
            let server = tokio::spawn(serve(listener, key));

            let dir = tempfile::tempdir().unwrap();
            let req = JoinRequest {
                target: Target::Address { host: "127.0.0.1".into(), port },
                username: "Tester".into(),
                device: uuid::Uuid::new_v4(),
                skin: rustbedrock::wardrobe::local_skin(&rustbedrock::storage::paths::Paths::resolve(Some(dir.path())).unwrap(), &Default::default()),
                radius: 6,
                pack_dir: dir.path().into(),
            };
            let session = connect(None, req).await.expect("transport connects");
            let (mut joined, mut stone, mut echoed, mut sent) = (false, false, false, false);
            while !(joined && stone && echoed) {
                match session.events.try_recv() {
                    Ok(Event::Joined { name, runtime_id, .. }) => {
                        assert_eq!((name.as_str(), runtime_id), ("Test world", 42));
                        joined = true;
                    }
                    Ok(Event::World(WorldEvent::Chunk(c))) => stone = !registry_mut().props(c.block(3, -60, 3)).is_air(),
                    Ok(Event::World(WorldEvent::Chat { message, .. })) if message.contains("hello server") => echoed = true,
                    Ok(Event::Closed(r)) => panic!("closed early: {r}"),
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
                if joined && stone && !sent {
                    sent = true;
                    session.send(Command::Chat("hello server".into()));
                }
            }
            drop(session);
            assert!(server.await.unwrap().contains("hello server"));
        })
        .await
        .expect("the session stalled");
    });
}
