use super::{
    Backend, CommandResult, Network, PEER_LIFETIME, check_pin, display_alias, fingerprint_valid,
    identity, local_peer,
};
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use localsend::{
    http::{
        client::ClientError,
        dto_v2::{PrepareUploadRequestDtoV2, RegisterDtoV2},
        server::{
            common::save::FileUploadTarget,
            v2::{PrepareUploadDecisionV2, SessionEndReasonV2},
        },
    },
    model::{discovery::ProtocolType, transfer::FileDto},
    reqwest::Body,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
    sync::{mpsc, oneshot},
};
use tokio_util::{io::ReaderStream, sync::CancellationToken};
use uuid::Uuid;

const MAX_FILES: usize = 32;
const MAX_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const OFFER_TIMEOUT: Duration = Duration::from_secs(90);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

pub(super) struct Incoming {
    id: String,
    files: HashSet<String>,
    decision: Option<oneshot::Sender<PrepareUploadDecisionV2>>,
    cancel: CancellationToken,
}

pub(super) struct Outgoing {
    id: String,
    pub(super) address: Ipv4Addr,
    pub(super) remote_id: Option<String>,
    pub(super) cancel: CancellationToken,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    session_id: String,
    alias: String,
    address: Ipv4Addr,
    sender_fingerprint: Option<String>,
    files: Vec<OfferedFile>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OfferedFile {
    id: String,
    name: String,
    size: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    transfer_id: String,
    file_id: String,
    direction: &'static str,
    bytes: u64,
    total: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferEvent {
    transfer_id: String,
    status: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceivedFile {
    session_id: String,
    file_id: String,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    transfer_id: String,
    offered: usize,
    sent: usize,
    outcome: &'static str,
    error: Option<String>,
    pin_required: bool,
}

#[derive(Clone, Serialize)]
pub struct SelectedFile {
    id: String,
    name: String,
    size: u64,
}

#[tauri::command]
pub async fn pick_localsend_files(
    app: AppHandle,
    state: State<'_, Backend>,
) -> CommandResult<Option<Vec<SelectedFile>>> {
    let mut attachments = state.attachments.lock().await;
    let (tx, rx) = oneshot::channel();
    app.dialog().file().pick_files(move |files| {
        let _ = tx.send(files);
    });
    let Some(paths) = rx
        .await
        .map_err(|_| "Could not open file selection".to_owned())?
    else {
        return Ok(None);
    };
    if paths.is_empty() || paths.len() > MAX_FILES {
        return Err(format!("Select between 1 and {MAX_FILES} regular files"));
    }

    let mut selected = Vec::with_capacity(paths.len());
    for path in paths {
        let path = path
            .into_path()
            .map_err(|_| "Select regular local files".to_owned())?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| safe_name(name))
            .ok_or_else(|| "One of the selected files has an unsupported name".to_owned())?;
        let metadata = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|_| format!("Could not read {name}"))?;
        if !metadata.is_file() {
            return Err(format!("{name} is not a regular file"));
        }
        selected.push((
            SelectedFile {
                id: Uuid::new_v4().to_string(),
                name: name.to_owned(),
                size: metadata.len(),
            },
            path,
        ));
    }
    if !within_budget(selected.iter().map(|(file, _)| file.size)) {
        return Err("The selection exceeds the transfer limit".into());
    }
    let files = selected.iter().map(|(file, _)| file.clone()).collect();
    *attachments = selected;
    Ok(Some(files))
}

fn emit_status(app: &AppHandle, transfer_id: &str, status: &'static str) {
    let _ = app.emit(
        "localsend-transfer-status",
        TransferEvent {
            transfer_id: transfer_id.to_owned(),
            status,
        },
    );
}

fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 200
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|ch| ch.is_control() || r#"<>:"/\|?*"#.contains(ch))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !["COM", "LPT"].into_iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

fn within_budget(sizes: impl Iterator<Item = u64>) -> bool {
    sizes
        .scan(0u64, |sum, size| {
            *sum = sum.saturating_add(size);
            Some(*sum)
        })
        .all(|total| total <= MAX_BYTES)
}

pub(super) async fn offer(
    network: &Arc<Network>,
    app: &AppHandle,
    session_id: String,
    ip: IpAddr,
    info: RegisterDtoV2,
    sender_fingerprint: Option<String>,
    files: HashMap<String, FileDto>,
    decision: oneshot::Sender<PrepareUploadDecisionV2>,
) {
    let IpAddr::V4(address) = ip else {
        let _ = decision.send(PrepareUploadDecisionV2::Decline);
        return;
    };
    let mut slot = network.incoming.lock().await;
    if network.stop.is_cancelled()
        || slot.is_some()
        || !local_peer(address)
        || info.protocol != ProtocolType::Https
        || !info.version.starts_with("2.")
        || files.is_empty()
        || files.len() > MAX_FILES
        || !within_budget(files.values().map(|file| file.size))
        || !files.iter().all(|(id, file)| {
            !id.is_empty()
                && id.len() <= 128
                && id == &file.id
                && safe_name(&file.file_name)
                && file.preview.is_none()
                && file.sha256.as_deref().is_none_or(fingerprint_valid)
        })
    {
        let _ = decision.send(PrepareUploadDecisionV2::Decline);
        return;
    }
    let mut offered: Vec<_> = files
        .values()
        .map(|file| OfferedFile {
            id: file.id.clone(),
            name: file.file_name.clone(),
            size: file.size,
        })
        .collect();
    offered.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    *slot = Some(Incoming {
        id: session_id.clone(),
        files: files.into_keys().collect(),
        decision: Some(decision),
        cancel: network.stop.child_token(),
    });
    let event = Offer {
        session_id: session_id.clone(),
        alias: display_alias(&info.alias),
        address,
        sender_fingerprint,
        files: offered,
    };
    let _ = app.emit("localsend-offer", event);
    let network = network.clone();
    let app = app.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = network.stop.cancelled() => {},
            _ = tokio::time::sleep(OFFER_TIMEOUT) => {},
        }
        let mut slot = network.incoming.lock().await;
        if slot
            .as_ref()
            .is_some_and(|offer| offer.id == session_id && offer.decision.is_some())
        {
            if let Some(decision) = slot.take().and_then(|offer| offer.decision) {
                let _ = decision.send(PrepareUploadDecisionV2::Decline);
            }
            emit_status(&app, &session_id, "offer-closed");
        }
    });
}

#[tauri::command]
pub async fn respond_localsend_offer(
    app: AppHandle,
    state: State<'_, Backend>,
    session_id: String,
    file_ids: Vec<String>,
) -> CommandResult<()> {
    let network = state.active().await?;
    let mut slot = network.incoming.lock().await;
    let offer = slot
        .as_mut()
        .filter(|offer| offer.id == session_id)
        .ok_or_else(|| "The incoming offer is no longer available".to_owned())?;
    let selected: HashSet<_> = file_ids.into_iter().collect();
    if !selected.is_subset(&offer.files) {
        return Err("Selection contains a file outside this offer".into());
    }
    let decision = offer
        .decision
        .take()
        .ok_or_else(|| "This offer was already answered".to_owned())?;
    let accept = !selected.is_empty();
    let reply = if accept {
        offer.files = selected.clone();
        PrepareUploadDecisionV2::Accept(selected)
    } else {
        PrepareUploadDecisionV2::Decline
    };
    let delivered = decision.send(reply).is_ok();
    if !accept || !delivered {
        *slot = None;
    }
    if !delivered {
        return Err("The sender closed the incoming offer".into());
    }
    emit_status(
        &app,
        &session_id,
        if accept { "accepted" } else { "declined" },
    );
    if accept {
        let network = network.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = network.stop.cancelled() => {},
                _ = tokio::time::sleep(UPLOAD_TIMEOUT) => {
                    if network.server.cancel_v2_session(&session_id).await {
                        clear_incoming(&network, &app, &session_id).await;
                    }
                },
            }
        });
    }
    Ok(())
}

pub(super) async fn clear_incoming(network: &Network, app: &AppHandle, session_id: &str) {
    let mut slot = network.incoming.lock().await;
    if slot.as_ref().is_some_and(|offer| offer.id == session_id) {
        if let Some(offer) = slot.take() {
            offer.cancel.cancel();
        }
        emit_status(app, session_id, "offer-closed");
    }
}

pub(super) async fn end_incoming(
    network: &Network,
    app: &AppHandle,
    session_id: &str,
    reason: SessionEndReasonV2,
) {
    let mut slot = network.incoming.lock().await;
    if slot.as_ref().is_some_and(|offer| offer.id == session_id)
        && let Some(offer) = slot.take()
        && reason == SessionEndReasonV2::Cancelled
    {
        offer.cancel.cancel();
        emit_status(app, session_id, "cancelled");
    }
}

pub(super) async fn receive(
    network: Arc<Network>,
    app: AppHandle,
    session_id: String,
    file_id: String,
    file: FileDto,
    target: oneshot::Sender<FileUploadTarget>,
) {
    let cancel = {
        let slot = network.incoming.lock().await;
        let Some(offer) = slot.as_ref().filter(|offer| {
            offer.id == session_id && offer.decision.is_none() && offer.files.contains(&file_id)
        }) else {
            return;
        };
        offer.cancel.clone()
    };
    let result = receive_file(
        &network.receive_dir,
        &app,
        &session_id,
        &file,
        target,
        cancel,
    )
    .await;
    match result {
        Ok(name) => {
            let _ = app.emit(
                "localsend-file-received",
                ReceivedFile {
                    session_id,
                    file_id,
                    name,
                },
            );
        }
        Err(_) => {
            let _ = app.emit("localsend-file-receive-error", (session_id, file_id));
        }
    }
}

async fn receive_file(
    directory: &Path,
    app: &AppHandle,
    session_id: &str,
    file: &FileDto,
    target: oneshot::Sender<FileUploadTarget>,
    cancel: CancellationToken,
) -> Result<String> {
    ensure!(safe_name(&file.file_name), "Unsafe filename");
    let staging = tempfile::Builder::new()
        .prefix(".fruitytransfer-")
        .tempfile_in(directory)?;
    let (result_tx, mut result_rx) = oneshot::channel();
    let (publish_tx, publish_rx) = oneshot::channel();
    let (progress_tx, mut progress_rx) = mpsc::channel(8);
    target
        .send(FileUploadTarget::PublishPath {
            file: staging.as_file().try_clone()?,
            verified_tx: result_tx,
            publish_rx,
            progress_tx: Some(progress_tx),
        })
        .map_err(|_| anyhow::anyhow!("The sender closed the upload"))?;

    let mut last = Instant::now();
    let mut progress_open = true;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => bail!("The upload was cancelled"),
            result = &mut result_rx => {
                result?.map_err(|_| anyhow::anyhow!("The LocalSend server rejected the file"))?;
                break;
            }
            bytes = progress_rx.recv(), if progress_open => {
                if let Some(bytes) = bytes {
                    if last.elapsed() >= PROGRESS_INTERVAL {
                        last = Instant::now();
                        let _ = app.emit("localsend-progress", Progress {
                            transfer_id: session_id.to_owned(), file_id: file.id.clone(),
                            direction: "receive", bytes, total: file.size,
                        });
                    }
                } else {
                    progress_open = false;
                }
            }
        }
    }
    ensure!(
        staging.as_file().metadata()?.len() == file.size,
        "Received size did not match the offer"
    );
    ensure!(
        !cancel.is_cancelled() && !publish_tx.is_closed(),
        "The upload was cancelled"
    );
    let original = Path::new(&file.file_name);
    let stem = original
        .file_stem()
        .and_then(|part| part.to_str())
        .unwrap_or(&file.file_name);
    let suffix = original
        .extension()
        .and_then(|part| part.to_str())
        .map_or_else(String::new, |part| format!(".{part}"));
    let mut staging = staging;
    for duplicate in 0..1000 {
        let name = if duplicate == 0 {
            file.file_name.clone()
        } else {
            format!("{stem} ({duplicate}){suffix}")
        };
        match staging.persist_noclobber(directory.join(&name)) {
            Ok(_) => {
                let _ = publish_tx.send(Ok(()));
                return Ok(name);
            }
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                staging = error.file
            }
            Err(error) => return Err(error.error.into()),
        }
    }
    bail!("Too many files with the same name")
}

struct Source {
    metadata: FileDto,
    file: File,
}

async fn load_source(path: PathBuf) -> Result<Source> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("The file needs a UTF-8 name")?;
    ensure!(safe_name(name), "Unsupported filename");
    ensure!(
        tokio::fs::symlink_metadata(&path).await?.is_file(),
        "Select a regular file"
    );
    let mut file = File::open(&path).await?;
    let metadata = file.metadata().await?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_BYTES,
        "The file exceeds the transfer limit or is not a regular file"
    );
    let size = metadata.len();
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 128 * 1024];
    let mut remaining = size;
    while remaining > 0 {
        let count = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..count]).await?;
        digest.update(&buffer[..count]);
        remaining -= count as u64;
    }
    ensure!(
        file.metadata().await?.len() == size,
        "The file was modified during preparation"
    );
    file.rewind().await?;
    let id = Uuid::new_v4().to_string();
    let mut sha256 = String::with_capacity(64);
    for byte in digest.finalize() {
        write!(&mut sha256, "{byte:02x}")?;
    }
    Ok(Source {
        metadata: FileDto {
            id,
            file_name: name.to_owned(),
            size,
            file_type: "application/octet-stream".to_owned(),
            sha256: Some(sha256),
            preview: None,
            metadata: None,
        },
        file,
    })
}

fn client_error(error: ClientError) -> String {
    match error {
        ClientError::Cancelled => "The transfer was cancelled".into(),
        ClientError::ResponseTooLarge => "The recipient sent a response that was too large".into(),
        ClientError::StatusCode(error) => match error.status {
            401 => "The receiver requires a valid PIN".into(),
            403 => "The receiver declined the transfer".into(),
            409 => "The receiver is busy with another transfer".into(),
            429 => "The receiver is limiting requests. Try again later.".into(),
            code => format!("The receiver returned HTTP {code}"),
        },
        _ => "The HTTPS request failed. Check LAN connectivity and the peer fingerprint.".into(),
    }
}

#[tauri::command]
pub async fn send_localsend_files(
    app: AppHandle,
    state: State<'_, Backend>,
    fingerprint: String,
    confirmed_fingerprint: Option<String>,
    pin: Option<String>,
    file_ids: Vec<String>,
) -> CommandResult<SendResult> {
    check_pin(pin.as_deref())?;
    if !fingerprint_valid(&fingerprint)
        || confirmed_fingerprint
            .as_deref()
            .is_some_and(|confirmed| !fingerprint.eq_ignore_ascii_case(confirmed))
    {
        return Err("Confirm the recipient's certificate fingerprint before sending".into());
    }
    let network = state.active().await?;
    let peer = network
        .peers
        .lock()
        .await
        .get(&fingerprint.to_ascii_uppercase())
        .filter(|(_, seen)| seen.elapsed() < PEER_LIFETIME)
        .map(|(peer, _)| peer.clone())
        .ok_or_else(|| "Refresh discovery before sending".to_owned())?;
    if !local_peer(peer.address) {
        return Err("The peer is no longer on a directly connected LAN".into());
    }
    if file_ids.is_empty() || file_ids.len() > MAX_FILES {
        return Err("Attach files before sending".into());
    }
    let paths = {
        let ids: HashSet<_> = file_ids.iter().collect();
        let attachments = state.attachments.lock().await;
        let paths: Vec<_> = attachments
            .iter()
            .filter(|(file, _)| ids.contains(&file.id))
            .map(|(_, path)| path.clone())
            .collect();
        if paths.len() != file_ids.len() {
            return Err("The file selection changed. Choose your files again.".into());
        }
        paths
    };
    if confirmed_fingerprint.is_some() {
        network
            .mark_trusted(&app, &peer)
            .await
            .map_err(|_| "Could not save this device as a trusted recipient".to_owned())?;
    } else if !identity::is_trusted(&network.identity_dir, &peer.fingerprint, &peer.alias)
        .await
        .map_err(|_| "Could not read the trusted recipient settings".to_owned())?
    {
        return Err(
            "Confirm this recipient's fingerprint before sending for the first time".into(),
        );
    }

    let cancel = network.stop.child_token();
    let id = Uuid::new_v4().to_string();
    {
        let mut slot = network.outgoing.lock().await;
        if slot.is_some() {
            return Err("Another outgoing transfer is active".into());
        }
        *slot = Some(Outgoing {
            id: id.clone(),
            address: peer.address,
            remote_id: None,
            cancel: cancel.clone(),
        });
    }
    // Keep ownership of the session even if the invoking window goes away.
    let task = tokio::spawn(async move {
        emit_status(&app, &id, "preparing");
        let mut result = SendResult {
            transfer_id: id.clone(),
            offered: paths.len(),
            sent: 0,
            outcome: "completed",
            error: None,
            pin_required: false,
        };
        if let Err(error) =
            send_selected(&network, &app, &peer, paths, pin, &cancel, &mut result).await
        {
            result.outcome = if cancel.is_cancelled() {
                "cancelled"
            } else if result.sent > 0 {
                "partial"
            } else {
                "failed"
            };
            result.error = Some(error.to_string());
        } else if result.sent != result.offered {
            result.outcome = "partial";
        }
        *network.outgoing.lock().await = None;
        emit_status(&app, &id, result.outcome);
        result
    });
    task.await
        .map_err(|_| "The LocalSend transfer task stopped".into())
}

async fn send_selected(
    network: &Network,
    app: &AppHandle,
    peer: &super::Peer,
    paths: Vec<PathBuf>,
    pin: Option<String>,
    cancel: &CancellationToken,
    result: &mut SendResult,
) -> Result<()> {
    let mut sources = Vec::with_capacity(paths.len());
    for path in paths {
        let source = tokio::select! {
            _ = cancel.cancelled() => bail!("The transfer was cancelled"),
            source = load_source(path) => source?,
        };
        sources.push(source);
    }
    ensure!(
        within_budget(sources.iter().map(|source| source.metadata.size)),
        "The selection exceeds the transfer limit"
    );
    ensure!(
        local_peer(peer.address),
        "The peer is no longer on a directly connected LAN"
    );
    let client = network.client(Some(peer.fingerprint.clone()), UPLOAD_TIMEOUT)?;
    let host = peer.address.to_string();
    let protocol = ProtocolType::Https;
    let files = sources
        .iter()
        .map(|source| (source.metadata.id.clone(), source.metadata.clone()))
        .collect();
    let payload = PrepareUploadRequestDtoV2 {
        info: network.info.clone(),
        files,
    };
    emit_status(app, &result.transfer_id, "awaiting-approval");
    let prepared = tokio::time::timeout(
        OFFER_TIMEOUT,
        client.prepare_upload(
            protocol,
            &host,
            peer.port,
            None,
            payload,
            pin.as_deref(),
            cancel.clone(),
        ),
    )
    .await
    .context("The receiver did not answer the offer in time")?
    .map_err(|error| {
        result.pin_required =
            matches!(&error, ClientError::StatusCode(status) if status.status == 401);
        anyhow::anyhow!(client_error(error))
    })?;
    let response = prepared
        .response
        .context("The receiver accepted no files")?;
    ensure!(
        prepared.status_code == 200
            && !response.session_id.is_empty()
            && response.session_id.len() <= 128
            && !response.files.is_empty()
            && response.files.iter().all(|(id, token)| {
                !token.is_empty()
                    && token.len() <= 512
                    && sources.iter().any(|source| source.metadata.id == *id)
            }),
        "The receiver returned an invalid transfer session"
    );
    if let Some(task) = network.outgoing.lock().await.as_mut() {
        task.remote_id = Some(response.session_id.clone());
    }
    for Source { metadata, file } in sources {
        let Some(token) = response.files.get(&metadata.id) else {
            continue;
        };
        let mut progress = Progress {
            transfer_id: result.transfer_id.clone(),
            file_id: metadata.id.clone(),
            direction: "send",
            bytes: 0,
            total: metadata.size,
        };
        let mut last = Instant::now();
        let events = app.clone();
        let stream = ReaderStream::with_capacity(file.take(metadata.size), 128 * 1024).inspect(
            move |chunk| {
                if let Ok(chunk) = chunk {
                    progress.bytes += chunk.len() as u64;
                    if last.elapsed() >= PROGRESS_INTERVAL || progress.bytes == progress.total {
                        last = Instant::now();
                        let _ = events.emit("localsend-progress", progress.clone());
                    }
                }
            },
        );
        let upload = client
            .upload(
                protocol,
                &host,
                peer.port,
                None,
                &response.session_id,
                &metadata.id,
                token,
                Body::wrap_stream(stream),
                cancel.clone(),
            )
            .await;
        if let Err(error) = upload {
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                client.cancel(protocol, &host, peer.port, &response.session_id),
            )
            .await;
            bail!("{}", client_error(error));
        }
        result.sent += 1;
    }
    Ok(())
}

#[tauri::command]
pub async fn cancel_localsend_transfer(
    app: AppHandle,
    state: State<'_, Backend>,
    transfer_id: String,
) -> CommandResult<()> {
    let network = state.active().await?;
    if let Some(task) = network
        .outgoing
        .lock()
        .await
        .as_ref()
        .filter(|task| task.id == transfer_id)
    {
        task.cancel.cancel();
        return Ok(());
    }
    {
        let mut slot = network.incoming.lock().await;
        if let Some(offer) = slot.as_mut().filter(|offer| offer.id == transfer_id) {
            offer.cancel.cancel();
            if let Some(decision) = offer.decision.take() {
                let _ = decision.send(PrepareUploadDecisionV2::Decline);
                *slot = None;
                emit_status(&app, &transfer_id, "cancelled");
                return Ok(());
            }
        } else {
            return Err("No active transfer has that ID".into());
        }
    }
    network.server.cancel_v2_session(&transfer_id).await;
    let mut slot = network.incoming.lock().await;
    if slot.as_ref().is_some_and(|offer| offer.id == transfer_id) {
        *slot = None;
        emit_status(&app, &transfer_id, "cancelled");
    }
    Ok(())
}
