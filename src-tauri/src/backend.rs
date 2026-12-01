mod identity;
pub(crate) mod transfer;

use anyhow::{Context, Result, ensure};
use localsend::{
    crypto::cert::SelfSignedCert,
    http::{
        client::LsHttpClientV2,
        dto_v2::RegisterDtoV2,
        server::{
            self, ServerConfigV2, ServerHandle, TlsConfig, v2::ServerEventV2, web::WebConfig,
        },
        state::ClientInfo,
    },
    model::discovery::{DeviceType, PROTOCOL_VERSION_V2, ProtocolType},
    multicast::{self, MulticastConfig, MulticastDevice, MulticastEvent, MulticastHandle},
    util::interface::InterfaceFilter,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use transfer::{Incoming, Outgoing};

const PEER_LIFETIME: Duration = Duration::from_secs(180);
const MAX_PEERS: usize = 128;
type CommandResult<T> = Result<T, String>;

#[derive(Default)]
pub struct Backend {
    network: Mutex<Option<Arc<Network>>>,
    identity: tokio::sync::OnceCell<Arc<SelfSignedCert>>,
    attachments: Mutex<Vec<(transfer::SelectedFile, PathBuf)>>,
}

struct Network {
    identity: Arc<SelfSignedCert>,
    info: RegisterDtoV2,
    server: ServerHandle,
    multicast: Option<MulticastHandle>,
    receive_dir: PathBuf,
    identity_dir: PathBuf,
    peers: Mutex<HashMap<String, (Peer, Instant)>>,
    incoming: Mutex<Option<Incoming>>,
    outgoing: Mutex<Option<Outgoing>>,
    stop: CancellationToken,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    fingerprint: String,
    alias: String,
    address: Ipv4Addr,
    port: u16,
    trusted: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInfo {
    fingerprint: String,
    port: u16,
    multicast_available: bool,
}

impl Network {
    async fn start(
        app: AppHandle,
        identity: Arc<SelfSignedCert>,
        identity_dir: PathBuf,
        pin: Option<String>,
    ) -> Result<Arc<Self>> {
        let receive_dir = tokio::fs::canonicalize(app.path().download_dir()?)
            .await
            .context("Could not open the Downloads folder")?;
        let alias = "FruityTransfer".to_owned();
        let version = PROTOCOL_VERSION_V2.to_owned();
        let device_model = Some(std::env::consts::OS.to_owned());
        let device_type = Some(DeviceType::Desktop);
        let fingerprint = identity.fingerprint.clone();
        let (server_tx, server_rx) = mpsc::channel(32);
        let (server_stop_tx, server_stop_rx) = oneshot::channel();
        let server = server::start_with_port(
            0,
            Some(TlsConfig {
                cert: identity.certificate_pem.clone(),
                private_key: identity.private_key_pem.clone(),
            }),
            ClientInfo {
                alias: alias.clone(),
                version: version.clone(),
                device_model: device_model.clone(),
                device_type: device_type.clone(),
                token: fingerprint.clone(),
            },
            None,
            Some(ServerConfigV2 {
                pin,
                verify_checksums: true,
                event_tx: server_tx,
            }),
            WebConfig::default(),
            server_stop_rx,
        )
        .await?;
        let port = server.port();
        let info = RegisterDtoV2 {
            alias: alias.clone(),
            version: version.clone(),
            device_model: device_model.clone(),
            device_type: device_type.clone(),
            fingerprint: fingerprint.clone(),
            port,
            protocol: ProtocolType::Https,
            download: false,
        };
        let (multicast_tx, multicast_rx) = mpsc::channel(32);
        let (multicast_stop_tx, multicast_stop_rx) = oneshot::channel();
        let multicast = multicast::start(
            MulticastConfig {
                group: multicast::DEFAULT_MULTICAST_GROUP,
                group_v6: None,
                port: multicast::DEFAULT_PORT,
                interface_filter: InterfaceFilter::default(),
                device: MulticastDevice {
                    alias,
                    version,
                    device_model,
                    device_type,
                    fingerprint,
                    port,
                    protocol: ProtocolType::Https,
                    download: false,
                },
                event_tx: multicast_tx,
            },
            multicast_stop_rx,
        )
        .await
        .ok();
        let network = Arc::new(Self {
            identity,
            info,
            server,
            multicast,
            receive_dir,
            identity_dir,
            peers: Mutex::default(),
            incoming: Mutex::default(),
            outgoing: Mutex::default(),
            stop: CancellationToken::new(),
        });
        let stop = network.stop.clone();
        tokio::spawn(async move {
            stop.cancelled().await;
            let _ = multicast_stop_tx.send(());
            let _ = server_stop_tx.send(());
        });
        tokio::spawn(network.clone().serve(app.clone(), server_rx));
        tokio::spawn(network.clone().listen(app, multicast_rx));
        Ok(network)
    }

    fn client(&self, fingerprint: Option<String>, timeout: Duration) -> Result<LsHttpClientV2> {
        Ok(LsHttpClientV2::try_new(
            &self.identity.private_key_pem,
            &self.identity.certificate_pem,
            fingerprint,
            Some(timeout),
        )?)
    }

    async fn probe(&self, address: Ipv4Addr, port: u16, pin: Option<String>) -> Result<Peer> {
        ensure!(
            port != 0 && local_peer(address),
            "The address must be on a directly connected IPv4 LAN"
        );
        let client = self.client(pin, Duration::from_secs(2))?;
        let host = address.to_string();
        let result = tokio::select! {
            _ = self.stop.cancelled() => anyhow::bail!("LocalSend is stopped"),
            result = client.register(ProtocolType::Https, &host, port, self.info.clone()) => result?,
        };
        let fingerprint = result
            .cert_fingerprint
            .context("The peer presented no certificate")?;
        ensure!(
            result.body.version.starts_with("2."),
            "The peer does not advertise LocalSend v2"
        );
        ensure!(
            !fingerprint.eq_ignore_ascii_case(&self.identity.fingerprint),
            "This is your own device"
        );
        Ok(Peer {
            fingerprint,
            alias: display_alias(&result.body.alias),
            address,
            port,
            trusted: false,
        })
    }

    async fn remember(&self, app: &AppHandle, mut peer: Peer) -> Peer {
        peer.fingerprint.make_ascii_uppercase();
        let mut peers = self.peers.lock().await;
        peer.trusted = identity::is_trusted(&self.identity_dir, &peer.fingerprint, &peer.alias)
            .await
            .unwrap_or(false);
        peers.retain(|_, (_, seen)| seen.elapsed() < PEER_LIFETIME);
        if peers.len() < MAX_PEERS || peers.contains_key(&peer.fingerprint) {
            peers.insert(peer.fingerprint.clone(), (peer.clone(), Instant::now()));
            let _ = app.emit("localsend-peer", &peer);
        }
        peer
    }

    async fn mark_trusted(&self, app: &AppHandle, confirmed: &Peer) -> Result<()> {
        let mut peers = self.peers.lock().await;
        identity::remember_trusted(&self.identity_dir, &confirmed.fingerprint, &confirmed.alias)
            .await?;
        if let Some((peer, _)) = peers.get_mut(&confirmed.fingerprint) {
            peer.trusted = peer.alias == confirmed.alias;
            let _ = app.emit("localsend-peer", &*peer);
        }
        Ok(())
    }

    async fn listen(self: Arc<Self>, app: AppHandle, mut events: mpsc::Receiver<MulticastEvent>) {
        loop {
            let event = tokio::select! {
                _ = self.stop.cancelled() => break,
                event = events.recv() => event,
            };
            match event {
                Some(MulticastEvent::Discovered {
                    ip: IpAddr::V4(address),
                    message,
                    ..
                }) if message.protocol == ProtocolType::Https
                    && fingerprint_valid(&message.fingerprint) =>
                {
                    if let Ok(peer) = self
                        .probe(address, message.port, Some(message.fingerprint))
                        .await
                    {
                        self.remember(&app, peer).await;
                    }
                }
                Some(MulticastEvent::SocketsFailed) => {
                    let _ = app.emit("localsend-network-error", "Multicast discovery stopped");
                    break;
                }
                None => break,
                _ => {}
            }
        }
    }

    async fn serve(self: Arc<Self>, app: AppHandle, mut events: mpsc::Receiver<ServerEventV2>) {
        loop {
            let event = tokio::select! {
                _ = self.stop.cancelled() => break,
                event = events.recv() => event,
            };
            let Some(event) = event else { break };
            match event {
                ServerEventV2::Register { ip, info } => {
                    if let IpAddr::V4(address) = ip.ip
                        && local_peer(address)
                        && info.port != 0
                        && info.protocol == ProtocolType::Https
                    {
                        self.remember(
                            &app,
                            Peer {
                                fingerprint: info.fingerprint,
                                alias: display_alias(&info.alias),
                                address,
                                port: info.port,
                                trusted: false,
                            },
                        )
                        .await;
                    }
                }
                ServerEventV2::PrepareUpload {
                    session_id,
                    ip,
                    info,
                    sender_fingerprint,
                    files,
                    decision_tx,
                } => {
                    transfer::offer(
                        &self,
                        &app,
                        session_id,
                        ip.ip,
                        info,
                        sender_fingerprint,
                        files,
                        decision_tx,
                    )
                    .await;
                }
                ServerEventV2::FileUpload {
                    session_id,
                    file_id,
                    file,
                    target_tx,
                } => {
                    let network = self.clone();
                    let app = app.clone();
                    tokio::spawn(async move {
                        transfer::receive(network, app, session_id, file_id, file, target_tx).await
                    });
                }
                ServerEventV2::SessionEnd { session_id, reason } => {
                    transfer::end_incoming(&self, &app, &session_id, reason).await;
                }
                ServerEventV2::PrepareUploadAborted { session_id } => {
                    transfer::clear_incoming(&self, &app, &session_id).await;
                }
                ServerEventV2::CancelReceived { ip, session_id } => {
                    if let Some(task) = self.outgoing.lock().await.as_ref()
                        && ip.ip == IpAddr::V4(task.address)
                        && task.remote_id.as_deref() == Some(session_id.as_str())
                    {
                        task.cancel.cancel();
                    }
                }
                ServerEventV2::ListenerFailed { .. } => {
                    let _ = app.emit("localsend-network-error", "The HTTPS listener stopped");
                    self.stop.cancel();
                }
            }
        }
    }
}

fn display_alias(alias: &str) -> String {
    alias
        .chars()
        .filter(|ch| !ch.is_control())
        .take(80)
        .collect()
}

fn fingerprint_valid(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn local_peer(address: Ipv4Addr) -> bool {
    if !(address.is_private() || address.is_link_local()) {
        return false;
    }
    let address = u32::from(address);
    if_addrs::get_if_addrs().is_ok_and(|interfaces| {
        interfaces.into_iter().any(|interface| {
            let if_addrs::IfAddr::V4(interface) = interface.addr else {
                return false;
            };
            let host = u32::from(interface.ip);
            let mask = u32::from(interface.netmask);
            let subnet = host & mask;
            mask != 0
                && address != host
                && address != subnet
                && address != (subnet | !mask)
                && address & mask == subnet
        })
    })
}

fn check_pin(pin: Option<&str>) -> CommandResult<()> {
    if pin.is_some_and(|pin| pin.is_empty() || pin.len() > 64 || pin.chars().any(char::is_control))
    {
        return Err("Enter a PIN between 1 and 64 bytes".into());
    }
    Ok(())
}

impl Backend {
    async fn active(&self) -> CommandResult<Arc<Network>> {
        self.network
            .lock()
            .await
            .as_ref()
            .filter(|network| !network.stop.is_cancelled())
            .cloned()
            .ok_or_else(|| "LocalSend is stopped".into())
    }
}

#[tauri::command]
pub async fn start_localsend(
    app: AppHandle,
    state: State<'_, Backend>,
    pin: Option<String>,
) -> CommandResult<NetworkInfo> {
    check_pin(pin.as_deref())?;
    let mut slot = state.network.lock().await;
    if let Some(previous) = slot.as_ref() {
        if !previous.stop.is_cancelled() {
            return Err("LocalSend is already running".into());
        }
        previous.wait_stopped().await;
    }
    let identity_dir = app
        .path()
        .app_local_data_dir()
        .map_err(|_| "Could not locate Fruity Transfer's local data folder".to_owned())?
        .join("localsend");
    let storage_dir = identity_dir.clone();
    let identity = state
        .identity
        .get_or_try_init(|| async {
            tokio::task::spawn_blocking(move || identity::load_or_create(&storage_dir))
                .await?
                .map(Arc::new)
        })
        .await
        .map_err(|_| "Could not load or save this device's LocalSend identity".to_owned())?;
    let network = Network::start(app, identity.clone(), identity_dir, pin)
        .await
        .map_err(|error| error.to_string())?;
    let info = network.info();
    if info.multicast_available {
        tokio::spawn(network.clone().announce());
    }
    *slot = Some(network);
    Ok(info)
}

impl Network {
    fn info(&self) -> NetworkInfo {
        NetworkInfo {
            fingerprint: self.identity.fingerprint.clone(),
            port: self.server.port(),
            multicast_available: self.multicast.is_some(),
        }
    }

    async fn announce(self: Arc<Self>) {
        if let Some(multicast) = &self.multicast {
            multicast.announce().await;
        }
    }

    async fn wait_stopped(&self) {
        self.stop.cancel();
        self.server.wait_stopped().await;
        if let Some(multicast) = &self.multicast {
            multicast.wait_stopped().await;
        }
    }
}

#[tauri::command]
pub async fn get_localsend_network(
    state: State<'_, Backend>,
) -> CommandResult<Option<NetworkInfo>> {
    Ok(state.active().await.ok().map(|network| network.info()))
}

#[tauri::command]
pub async fn stop_localsend(state: State<'_, Backend>) -> CommandResult<()> {
    let mut slot = state.network.lock().await;
    if let Some(network) = slot.take() {
        network.wait_stopped().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn discover_localsend(state: State<'_, Backend>) -> CommandResult<()> {
    let network = state.active().await?;
    if network.multicast.is_none() {
        return Err("Multicast is unavailable. Use a peer's local address and port.".into());
    }
    network.announce().await;
    Ok(())
}

#[tauri::command]
pub async fn list_localsend_peers(state: State<'_, Backend>) -> CommandResult<Vec<Peer>> {
    let network = state.active().await?;
    let mut peers = network.peers.lock().await;
    peers.retain(|_, (_, seen)| seen.elapsed() < PEER_LIFETIME);
    let mut result: Vec<_> = peers.values().map(|(peer, _)| peer.clone()).collect();
    result.sort_by(|a, b| {
        a.alias
            .cmp(&b.alias)
            .then(a.fingerprint.cmp(&b.fingerprint))
    });
    Ok(result)
}

#[tauri::command]
pub async fn connect_localsend_peer(
    app: AppHandle,
    state: State<'_, Backend>,
    address: Ipv4Addr,
    port: u16,
) -> CommandResult<Peer> {
    let network = state.active().await?;
    let peer = network
        .probe(address, port, None)
        .await
        .map_err(|_| "Could not reach a LocalSend v2 HTTPS peer at that LAN address".to_owned())?;
    Ok(network.remember(&app, peer).await)
}
