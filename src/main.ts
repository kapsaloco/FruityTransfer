import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { version as packageVersion } from "../package.json";
import appLicense from "../LICENSE?raw";
import fruityUiLicense from "./styles/fruity/LICENSE?raw";
import localSendLicense from "../src-tauri/vendor/localsend/LICENSE?raw";
import { bindFruityCopy, initFruity } from "./styles/fruity/v1.1.3/components";
import { FRUITY_UI_VERSION } from "./styles/fruity/v1.1.3/version";

type Peer = {
  fingerprint: string;
  alias: string;
  address: string;
  port: number;
  trusted: boolean;
};

type NetworkInfo = {
  fingerprint: string;
  port: number;
  multicastAvailable: boolean;
};

type Offer = {
  sessionId: string;
  alias: string;
  address: string;
  senderFingerprint: string | null;
  files: { id: string; name: string; size: number }[];
};

type Progress = {
  transferId: string;
  fileId: string;
  direction: "send" | "receive";
  bytes: number;
  total: number;
};

type TransferStatus = { transferId: string; status: string };
type SendResult = { offered: number; sent: number; outcome: string; error: string | null; pinRequired: boolean };
type ReceivedFile = { sessionId: string; fileId: string; name: string };
type ReceiveTransfer = { id: string; files: Map<string, string>; saved: number; failed: number };
type Tone = "success" | "warning" | "error";
type ConnectionOptions = { pin: string; verifyBeforeSend: boolean };
type SelectedFile = { id: string; name: string; size: number };

const optionsKey = "fruitytransfer.connection-options";

function readOptions(): ConnectionOptions {
  try {
    const saved = JSON.parse(localStorage.getItem(optionsKey) ?? "null");
    return { pin: typeof saved?.pin === "string" ? saved.pin : "", verifyBeforeSend: saved?.verifyBeforeSend === true };
  } catch {
    return { pin: "", verifyBeforeSend: false };
  }
}

function element<T extends HTMLElement = HTMLElement>(id: string): T {
  const match = document.getElementById(id);
  if (!match) throw new Error(`Missing element ${id}`);
  return match as T;
}

function status(id: string, message: string, tone?: Tone) {
  const target = element(id);
  target.className = tone ? `fr-status fr-status--${tone}` : "fr-status";
  target.textContent = message;
}

function errorMessage(error: unknown) {
  return typeof error === "string" ? error : error instanceof Error ? error.message : "Something went wrong.";
}

function formatBytes(bytes: number) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let unit = 0;
  while (bytes >= 1024 && unit < units.length - 1) {
    bytes /= 1024;
    unit++;
  }
  return `${new Intl.NumberFormat(undefined, { maximumFractionDigits: unit ? 1 : 0 }).format(bytes)} ${units[unit]}`;
}

const native = isTauri();
const disposeFruity = initFruity();
const subscriptions: UnlistenFn[] = [];
const peers = new Map<string, Peer>();
const peerRows = new Map<string, HTMLLIElement>();
const pickFilesButton = element<HTMLButtonElement>("pick-files");
const sendFilesButton = element<HTMLButtonElement>("send-files");
const refreshButton = element<HTMLButtonElement>("refresh-peers");
const manualButton = element<HTMLButtonElement>("manual-open");
const receivePin = element<HTMLInputElement>("receive-pin");
const verifyBeforeSend = element<HTMLInputElement>("verify-before-send");
const verifyPeer = element<HTMLInputElement>("verify-peer");
const sendPin = element<HTMLInputElement>("send-pin");
const settingsDialog = element<HTMLDialogElement>("settings-dialog");
const sendDialog = element<HTMLDialogElement>("send-dialog");
const manualDialog = element<HTMLDialogElement>("manual-dialog");
const offerDialog = element<HTMLDialogElement>("offer-dialog");
const offerAccept = element<HTMLButtonElement>("offer-accept");
const offerDecline = element<HTMLButtonElement>("offer-decline");

let network: NetworkInfo | undefined;
let options = readOptions();
let networkBusy = false;
let refreshing = false;
let sending = false;
let picking = false;
let attachedFiles: SelectedFile[] = [];
let sendId: string | undefined;
let selectedPeerId: string | undefined;
let offer: Offer | undefined;
let receiving: ReceiveTransfer | undefined;
let answering = false;
let disposed = false;

element("ui-version").textContent = FRUITY_UI_VERSION;
element("about-ui-version").textContent = FRUITY_UI_VERSION;
element("about-app-license").textContent = appLicense;
element("about-ui-license").textContent = fruityUiLicense;
element("about-localsend-license").textContent = localSendLicense;
const aboutAppVersion = element("about-app-version");
const displayAppVersion = (version: string) => version.replace(/^(\d+\.\d+)\.0$/, "$1");
aboutAppVersion.textContent = displayAppVersion(packageVersion);
if (native) {
  void getVersion().then((version) => { aboutAppVersion.textContent = displayAppVersion(version); }).catch(() => undefined);
}

const disposeCopy = bindFruityCopy(
  element<HTMLButtonElement>("copy-fingerprint"),
  () => network?.fingerprint ?? "",
  (text) => navigator.clipboard.writeText(text),
  (message) => { element("identity-note").textContent = message; },
);

function updateControls() {
  pickFilesButton.disabled = !native || picking || sending;
  for (const button of element("attached-files").querySelectorAll<HTMLButtonElement>("button")) {
    button.disabled = picking || sending;
  }
  element("network-indicator").dataset.online = String(!!network);
  refreshButton.disabled = !network?.multicastAvailable || networkBusy || refreshing;
  manualButton.disabled = !network || networkBusy;
  for (const [id, row] of peerRows) {
    const button = row.querySelector("button")!;
    button.disabled = !network || networkBusy || sending;
    button.setAttribute("aria-pressed", String(id === selectedPeerId));
  }
  const peer = selectedPeer();
  element("send-selection").hidden = !peer;
  element("selected-device").textContent = peer ? `To ${peer.alias || peer.address}` : "";
  sendFilesButton.disabled = !canSend();
}

function selectedPeer() {
  return selectedPeerId ? peers.get(selectedPeerId) : undefined;
}

function canSend() {
  return !!network && !networkBusy && !sending && !picking && attachedFiles.length > 0 && !!selectedPeer();
}

function networkStatus(message: string) {
  element("network-status").textContent = message;
}

function showSendResult(state?: "match" | "mismatch" | "invalid", message = "", detail = "") {
  const result = element("send-result");
  if (state) result.dataset.state = state;
  else delete result.dataset.state;
  element("send-result-message").textContent = message;
  element("send-result-detail").textContent = detail;
  result.hidden = !state;
}

function renderAttachments() {
  const list = element("attached-files");
  const rows = attachedFiles.map((file) => {
    const row = element<HTMLTemplateElement>("attached-file-row").content.firstElementChild!.cloneNode(true) as HTMLLIElement;
    row.querySelector("[data-file-name]")!.textContent = file.name;
    row.querySelector("[data-file-size]")!.textContent = formatBytes(file.size);
    const remove = row.querySelector("button")!;
    remove.setAttribute("aria-label", `Remove ${file.name}`);
    remove.addEventListener("click", () => {
      attachedFiles = attachedFiles.filter((item) => item.id !== file.id);
      renderAttachments();
      pickFilesButton.focus();
    });
    return row;
  });
  list.replaceChildren(...rows);
  list.hidden = !rows.length;
  pickFilesButton.textContent = rows.length ? "Change files…" : "Attach files…";
  const count = rows.length;
  const label = `${count} ${count === 1 ? "file" : "files"}`;
  const total = attachedFiles.reduce((sum, file) => sum + file.size, 0);
  element("attachment-summary").textContent = count
    ? `${label} attached · ${formatBytes(total)}`
    : "Attach files, then choose a nearby device.";
  showSendResult();
  updateControls();
}

pickFilesButton.addEventListener("click", async () => {
  picking = true;
  const errorNote = element("attachment-error");
  errorNote.hidden = true;
  updateControls();
  try {
    const files = await invoke<SelectedFile[] | null>("pick_localsend_files");
    if (files) {
      attachedFiles = files;
      renderAttachments();
    }
  } catch (error) {
    errorNote.textContent = errorMessage(error);
    errorNote.hidden = false;
  } finally {
    picking = false;
    updateControls();
    pickFilesButton.focus();
  }
});

function openSend(peer: Peer, pinRequired = false, confirmed = false) {
  if (!canSend()) return;
  const count = attachedFiles.length;
  element("send-destination").textContent = `Send ${count} ${count === 1 ? "file" : "files"} to ${peer.alias || peer.address}.`;
  element("peer-fingerprint").textContent = peer.fingerprint;
  element<HTMLFormElement>("send-form").reset();
  const showFingerprint = (!peer.trusted || options.verifyBeforeSend) && !confirmed;
  element("peer-fingerprint-field").hidden = !showFingerprint;
  element("verify-peer-field").hidden = !showFingerprint;
  verifyPeer.required = showFingerprint;
  verifyPeer.checked = confirmed;
  sendPin.required = pinRequired;
  element("send-pin-label").textContent = pinRequired ? "Recipient PIN (required)" : "Recipient PIN (if required)";
  sendDialog.addEventListener("close", () => {
    if (!sendFilesButton.disabled) sendFilesButton.focus();
  }, { once: true });
  sendDialog.showModal();
  if (pinRequired) sendPin.focus();
}

sendFilesButton.addEventListener("click", () => {
  const peer = selectedPeer();
  if (!peer || !canSend()) return;
  if (!peer.trusted || options.verifyBeforeSend) openSend(peer);
  else void sendFiles(peer, null, false);
});

function rememberPeer(peer: Peer) {
  peers.set(peer.fingerprint, peer);
  let row = peerRows.get(peer.fingerprint);
  if (!row) {
    row = element<HTMLTemplateElement>("peer-row").content.firstElementChild!.cloneNode(true) as HTMLLIElement;
    const button = row.querySelector("button")!;
    button.addEventListener("click", () => {
      selectedPeerId = peer.fingerprint;
      showSendResult();
      updateControls();
    });
    peerRows.set(peer.fingerprint, row);
    element("peer-list").append(row);
    button.disabled = !network || networkBusy || sending;
  }
  row.querySelector("[data-peer-name]")!.textContent = peer.alias || "Unnamed device";
  row.querySelector("[data-peer-address]")!.textContent = `${peer.address}:${peer.port}`;
  const trustStatus = peer.trusted ? "Verified" : "Unverified";
  row.querySelector("[data-peer-trust]")!.textContent = trustStatus;
  row.querySelector("button")!.setAttribute("aria-label", `Select ${peer.alias || peer.address}, ${trustStatus}`);
  if (selectedPeerId === peer.fingerprint) updateControls();
}

function updatePeerEmpty() {
  const empty = element("peer-empty");
  empty.hidden = peers.size > 0;
  element("peer-list").hidden = !empty.hidden;
  empty.textContent = refreshing ? "Looking for nearby devices…"
    : !network ? "Discovery is unavailable while offline."
    : network.multicastAvailable ? "No devices found. Open LocalSend on another device or connect by IP."
    : "Multicast is unavailable. Connect by IP to reach a nearby device.";
}

async function syncPeers() {
  const current = network;
  if (!current) return;
  const snapshot = await invoke<Peer[]>("list_localsend_peers");
  if (network !== current) return;
  const present = new Set(snapshot.map((peer) => peer.fingerprint));
  for (const [fingerprint, row] of peerRows) {
    if (present.has(fingerprint)) continue;
    if (row.contains(document.activeElement)) (refreshButton.disabled ? manualButton : refreshButton).focus();
    row.remove();
    peerRows.delete(fingerprint);
    peers.delete(fingerprint);
    if (selectedPeerId === fingerprint) {
      selectedPeerId = undefined;
      if (sendDialog.open) sendDialog.close();
    }
  }
  snapshot.forEach(rememberPeer);
  updatePeerEmpty();
  updateControls();
}

function clearOffer() {
  offer = undefined;
  if (offerDialog.open) offerDialog.close();
}

function goOffline() {
  network = undefined;
  selectedPeerId = undefined;
  sendId = undefined;
  receiving = undefined;
  clearOffer();
  if (sendDialog.open) sendDialog.close();
  if (manualDialog.open) manualDialog.close();
  peers.clear();
  peerRows.clear();
  element("peer-list").replaceChildren();
  element("local-identity").hidden = true;
  element("identity-note").textContent = "";
  element("send-task").hidden = true;
  element("receive-task").hidden = true;
  networkStatus("Offline");
  status("receive-status", "Incoming transfers are unavailable while offline.");
  element("receive-status").hidden = !element("receive-result").hidden;
  updatePeerEmpty();
}

element("options-open").addEventListener("click", () => {
  receivePin.value = options.pin;
  verifyBeforeSend.checked = options.verifyBeforeSend;
  element("options-error").hidden = true;
});

element<HTMLFormElement>("options-form").addEventListener("submit", (event) => {
  if (event.submitter?.getAttribute("formmethod") === "dialog") return;
  event.preventDefault();
  const pin = receivePin.value;
  const errorNote = element("options-error");
  if (new TextEncoder().encode(pin).length > 64 || /\p{Cc}/u.test(pin)) {
    errorNote.textContent = "Enter a shorter PIN without control characters.";
    errorNote.hidden = false;
    receivePin.focus();
    return;
  }
  const next: ConnectionOptions = { pin, verifyBeforeSend: verifyBeforeSend.checked };
  try {
    localStorage.setItem(optionsKey, JSON.stringify(next));
    options = next;
    settingsDialog.close();
  } catch {
    errorNote.textContent = "Could not save your connection options.";
    errorNote.hidden = false;
  }
});

async function showOnline(info: NetworkInfo) {
  network = info;
  element("local-fingerprint").textContent = info.fingerprint;
  element("local-identity").hidden = false;
  element("identity-note").textContent = `Listening on port ${info.port}. Share the fingerprint through a trusted channel.`;
  networkStatus(info.multicastAvailable ? "Online" : "Online · Connect by IP");
  updateControls();
  if (!offer) status("receive-status", "Listening for incoming files.");
  await syncPeers();
}

async function startNetwork() {
  if (network) return;
  networkBusy = true;
  updateControls();
  try {
    networkStatus("Going online…");
    await showOnline(await invoke<NetworkInfo>("start_localsend", { pin: options.pin || null }));
  } catch (error) {
    networkStatus(errorMessage(error));
  } finally {
    networkBusy = false;
    updateControls();
    updatePeerEmpty();
  }
}

refreshButton.addEventListener("click", async () => {
  refreshing = true;
  updateControls();
  updatePeerEmpty();
  try {
    await invoke("discover_localsend");
    await syncPeers();
  } catch (error) {
    networkStatus(errorMessage(error));
  } finally {
    refreshing = false;
    updateControls();
    updatePeerEmpty();
  }
});

const manualConnect = element<HTMLButtonElement>("manual-connect");
element<HTMLFormElement>("manual-form").addEventListener("submit", async (event) => {
  if (event.submitter !== manualConnect) return;
  event.preventDefault();
  const errorNote = element("manual-error");
  errorNote.hidden = true;
  manualConnect.disabled = true;
  try {
    const current = network;
    const peer = await invoke<Peer>("connect_localsend_peer", {
      address: element<HTMLInputElement>("manual-address").value.trim(),
      port: element<HTMLInputElement>("manual-port").valueAsNumber,
    });
    if (!current || network !== current) return;
    rememberPeer(peer);
    updatePeerEmpty();
    manualDialog.close();
    peerRows.get(peer.fingerprint)?.querySelector("button")?.focus();
  } catch (error) {
    errorNote.textContent = errorMessage(error);
    errorNote.hidden = false;
  } finally {
    manualConnect.disabled = false;
  }
});

function resetProgress(direction: "send" | "receive") {
  element<HTMLProgressElement>(`${direction}-progress`).removeAttribute("value");
  element(`${direction}-bytes`).textContent = "";
}

element<HTMLFormElement>("send-form").addEventListener("submit", (event) => {
  if (event.submitter?.getAttribute("formmethod") === "dialog") return;
  event.preventDefault();
  const peer = selectedPeer();
  if (peer && canSend()) void sendFiles(peer, sendPin.value || null, verifyPeer.checked);
});

async function sendFiles(peer: Peer, pin: string | null, confirmed: boolean) {
  const fingerprint = peer.fingerprint;
  let promptForPin = false;
  sending = true;
  sendId = undefined;
  updateControls();
  if (sendDialog.open) sendDialog.close();
  showSendResult();
  resetProgress("send");
  element("send-phase").textContent = "Preparing your files…";
  element("send-task").hidden = false;
  try {
    const result = await invoke<SendResult>("send_localsend_files", {
      fingerprint, confirmedFingerprint: confirmed ? fingerprint : null, pin, fileIds: attachedFiles.map((file) => file.id),
    });
    if (result.pinRequired) {
      promptForPin = true;
      showSendResult("invalid", "Recipient PIN required", result.error ?? "");
    } else if (result.outcome === "completed") {
      showSendResult("match", "Files sent", `Sent ${result.sent} of ${result.offered} files.`);
    } else {
      const summary = `Sent ${result.sent} of ${result.offered} files.`;
      const label = result.outcome === "failed" ? "Transfer failed"
        : result.outcome === "cancelled" ? "Transfer cancelled" : "Transfer partially complete";
      showSendResult(result.outcome === "failed" ? "mismatch" : "invalid", label,
        result.error ? `${summary} ${result.error}` : summary);
    }
  } catch (error) {
    showSendResult("mismatch", "Transfer failed", errorMessage(error));
  } finally {
    sendId = undefined;
    sending = false;
    element("send-task").hidden = true;
    element<HTMLButtonElement>("send-cancel").disabled = true;
    updateControls();
    if (promptForPin && selectedPeerId === fingerprint) openSend(selectedPeer() ?? peer, true, confirmed);
    else if (!sendFilesButton.disabled) sendFilesButton.focus();
  }
}

function showOffer(next: Offer) {
  offer = next;
  const sender = next.alias || next.address;
  element<HTMLButtonElement>("receive-tab").click();
  element("offer-sender").textContent = `${sender} (${next.address}) · ${next.files.length} file${next.files.length === 1 ? "" : "s"}`;
  const identity = element<HTMLDetailsElement>("offer-identity");
  identity.open = false;
  identity.hidden = !next.senderFingerprint;
  element("offer-fingerprint").textContent = next.senderFingerprint ?? "";
  element("offer-unverified").hidden = !!next.senderFingerprint;
  const controls = next.files.map((file) => {
    const row = element<HTMLTemplateElement>("offered-file-row").content.firstElementChild!.cloneNode(true) as HTMLLabelElement;
    row.querySelector("input")!.value = file.id;
    row.querySelector("[data-file-name]")!.textContent = file.name;
    row.querySelector("[data-file-size]")!.textContent = formatBytes(file.size);
    return row;
  });
  element("offer-files").replaceChildren(...controls);
  element("offer-error").hidden = true;
  element("receive-result").hidden = true;
  element("receive-status").hidden = false;
  status("receive-status", `Incoming offer from ${sender}.`);
  if (!offerDialog.open) offerDialog.showModal();
}

async function respond(accept: boolean) {
  const current = offer;
  if (!current || answering) return;
  const errorNote = element("offer-error");
  const fileIds = accept
    ? Array.from(element("offer-files").querySelectorAll<HTMLInputElement>("input:checked"), (input) => input.value)
    : [];
  if (accept && !fileIds.length) {
    errorNote.textContent = "Select at least one file to accept.";
    errorNote.hidden = false;
    return;
  }

  answering = true;
  offerAccept.disabled = true;
  offerDecline.disabled = true;
  errorNote.hidden = true;
  if (accept) {
    const selected = new Set(fileIds);
    receiving = {
      id: current.sessionId,
      files: new Map(current.files.filter((file) => selected.has(file.id)).map((file) => [file.id, file.name])),
      saved: 0,
      failed: 0,
    };
    element("receive-files").replaceChildren();
    element("receive-files").hidden = true;
    element("receive-count").textContent = `Waiting for ${fileIds.length} selected file${fileIds.length === 1 ? "" : "s"}…`;
    element("receive-task").hidden = false;
    element<HTMLButtonElement>("receive-cancel").disabled = false;
    element("receive-status").hidden = true;
    resetProgress("receive");
  }

  try {
    await invoke("respond_localsend_offer", { sessionId: current.sessionId, fileIds });
    if (offer === current) clearOffer();
    if (!accept) status("receive-status", "Incoming offer declined.");
  } catch (error) {
    if (receiving?.id === current.sessionId) {
      receiving = undefined;
      element("receive-task").hidden = true;
      showReceiveResult("mismatch", "Could not accept files", errorMessage(error));
    }
    if (offer === current) {
      errorNote.textContent = errorMessage(error);
      errorNote.hidden = false;
    }
  } finally {
    answering = false;
    offerAccept.disabled = false;
    offerDecline.disabled = false;
  }
}

offerAccept.addEventListener("click", () => void respond(true));
offerDecline.addEventListener("click", () => void respond(false));
offerDialog.addEventListener("cancel", (event) => {
  event.preventDefault();
  void respond(false);
});

function onProgress(data: Progress) {
  if (data.direction === "send" ? sendId !== data.transferId : receiving?.id !== data.transferId) return;
  const progress = element<HTMLProgressElement>(`${data.direction}-progress`);
  progress.value = data.total === 0 ? 100 : (data.bytes / data.total) * 100;
  const file = (data.direction === "receive" ? receiving?.files.get(data.fileId) : undefined);
  element(`${data.direction}-bytes`).textContent =
    `${file ? `${file} · ` : ""}${formatBytes(data.bytes)} of ${formatBytes(data.total)}`;
  if (data.direction === "send") element("send-phase").textContent = "Sending files…";
}

function onTransferStatus(data: TransferStatus) {
  if (data.status === "preparing" && sending) {
    sendId = data.transferId;
    resetProgress("send");
    element("send-task").hidden = false;
    element("send-phase").textContent = "Preparing selected files…";
    element<HTMLButtonElement>("send-cancel").disabled = false;
  }
  if (data.status === "awaiting-approval" && data.transferId === sendId) {
    element("send-phase").textContent = "Waiting for the recipient to approve…";
  }
  if (data.transferId === offer?.sessionId && (data.status === "offer-closed" || data.status === "cancelled")) {
    clearOffer();
    status("receive-status", "The incoming offer closed.", "warning");
  }
  if (data.transferId === receiving?.id && (data.status === "cancelled" || data.status === "offer-closed")) {
    const saved = receiving.saved;
    receiving = undefined;
    element("receive-task").hidden = true;
    showReceiveResult("invalid", "Incoming transfer stopped", saved ? receivedSummary(saved) : "");
  }
}

function receivedSummary(count: number) {
  return `${count} ${count === 1 ? "file" : "files"} saved to Downloads.`;
}

function showReceiveResult(state: "match" | "mismatch" | "invalid", message: string, detail = "") {
  const result = element("receive-result");
  result.dataset.state = state;
  element("receive-result-message").textContent = message;
  element("receive-result-detail").textContent = detail;
  element("receive-status").hidden = true;
  result.hidden = false;
}

function recordFile(sessionId: string, fileId: string, savedName?: string) {
  if (!receiving || receiving.id !== sessionId) return;
  const offeredName = receiving.files.get(fileId);
  if (offeredName === undefined) return;
  receiving.files.delete(fileId);
  if (savedName !== undefined) receiving.saved++;
  else receiving.failed++;

  const row = element<HTMLTemplateElement>("received-file-row").content.firstElementChild!.cloneNode(true) as HTMLLIElement;
  row.querySelector("bdi")!.textContent = savedName ?? `${offeredName} could not be saved.`;
  const files = element("receive-files");
  files.hidden = false;
  files.append(row);

  if (receiving.files.size) {
    element("receive-count").textContent = `${receiving.files.size} file${receiving.files.size === 1 ? "" : "s"} remaining`;
    return;
  }

  const { saved, failed } = receiving;
  receiving = undefined;
  element("receive-task").hidden = true;
  if (!failed) showReceiveResult("match", receivedSummary(saved));
  else if (!saved) showReceiveResult("mismatch", "No files could be saved");
  else showReceiveResult("invalid", receivedSummary(saved), `${failed} ${failed === 1 ? "file" : "files"} could not be saved.`);
}

async function cancelTransfer(button: HTMLButtonElement, transferId: string | undefined, report: (message: string) => void) {
  if (!transferId) return;
  button.disabled = true;
  try {
    await invoke("cancel_localsend_transfer", { transferId });
    if (transferId === sendId) element("send-phase").textContent = "Cancelling…";
  } catch (error) {
    button.disabled = false;
    report(errorMessage(error));
  }
}

const sendCancel = element<HTMLButtonElement>("send-cancel");
sendCancel.addEventListener("click", () => void cancelTransfer(sendCancel, sendId,
  (message) => showSendResult("mismatch", "Could not cancel transfer", message)));
const receiveCancel = element<HTMLButtonElement>("receive-cancel");
receiveCancel.addEventListener("click", () => void cancelTransfer(receiveCancel, receiving?.id,
  (message) => { element("receive-count").textContent = `Could not cancel transfer. ${message}`; }));

async function subscribe<T>(name: string, callback: (data: T) => void) {
  const unlisten = await listen<T>(name, ({ payload }) => callback(payload));
  if (disposed) unlisten();
  else subscriptions.push(unlisten);
}

function bindWindowControls() {
  const appWindow = getCurrentWindow();
  const maximize = element<HTMLButtonElement>("window-maximize");
  const report = (error: unknown) => networkStatus(errorMessage(error));
  const updateMaximize = async () => {
    const maximized = await appWindow.isMaximized();
    element("titlebar").dataset.windowState = maximized ? "maximized" : "normal";
    maximize.setAttribute("aria-label", maximized ? "Restore" : "Maximize");
    element("window-maximize-glyph").setAttribute("d", maximized ? "M2 4h6v6H2z M4 4V2h6v6H8" : "M2 2h8v8H2z");
  };
  element("window-minimize").addEventListener("click", () => void appWindow.minimize().catch(report));
  maximize.addEventListener("click", () => void appWindow.toggleMaximize().then(updateMaximize).catch(report));
  element("window-close").addEventListener("click", () => void appWindow.close().catch(report));
  element("window-controls").hidden = false;
  void updateMaximize().catch(report);
  void appWindow.onResized(() => { void updateMaximize().catch(report); }).then((unlisten) => {
    if (disposed) unlisten();
    else subscriptions.push(unlisten);
  }).catch(report);
}

networkBusy = native;
updateControls();

if (native) {
  bindWindowControls();
  void Promise.all([
    subscribe<Peer>("localsend-peer", (peer) => {
      if (!network && !networkBusy) return;
      rememberPeer(peer);
      updatePeerEmpty();
    }),
    subscribe<Offer>("localsend-offer", showOffer),
    subscribe<Progress>("localsend-progress", onProgress),
    subscribe<TransferStatus>("localsend-transfer-status", onTransferStatus),
    subscribe<ReceivedFile>("localsend-file-received", (data) => recordFile(data.sessionId, data.fileId, data.name)),
    subscribe<[string, string]>("localsend-file-receive-error", ([session, file]) => recordFile(session, file)),
    subscribe<string>("localsend-network-error", (message) => {
      if (message === "Multicast discovery stopped" && network) {
        network.multicastAvailable = false;
      } else {
        goOffline();
      }
      networkStatus(network ? "Online · Connect by IP" : message);
      updateControls();
      updatePeerEmpty();
    }),
  ]).then(async () => {
    if (disposed) return;
    const existing = await invoke<NetworkInfo | null>("get_localsend_network");
    if (disposed) return;
    if (existing) await showOnline(existing);
    else {
      await startNetwork();
      return;
    }
    networkBusy = false;
    updateControls();
  }).catch((error: unknown) => {
    networkBusy = false;
    updateControls();
    networkStatus(errorMessage(error));
  });
} else {
  networkStatus("Browser preview. Open the desktop app to use LocalSend.");
}

const peerTimer = window.setInterval(() => {
  if (network && !networkBusy && !refreshing) void syncPeers().catch(() => undefined);
}, 15_000);

import.meta.hot?.dispose(() => {
  disposed = true;
  clearInterval(peerTimer);
  disposeFruity();
  disposeCopy();
  subscriptions.forEach((unlisten) => unlisten());
});
