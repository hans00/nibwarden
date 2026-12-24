//! The browser extension's newer desktop protocol, the Bitwarden SDK's IPC: Noise-encrypted,
//! fragmented RPC between endpoints. The extension sends it on a native messaging port of
//! its own, to the desktop app's renderer (`DesktopRenderer`), and uses it for biometrics
//! when bitwarden.com turns on its `BiometricsSDKIPC` flag; the older native messages then
//! go unused.
//!
//! The SDK's own client runs here with the transport below: each `bitwarden-ipc-message`
//! from the extension goes in, and every message out goes back as the desktop app sends
//! them, forwarded from its renderer. The RPC handlers ask nibwardend, which asks the user,
//! as for the native messages.
//!
//! The request and response types copy the SDK's (`bitwarden-shared-unlock`, compiled for
//! WebAssembly only): the same names and the same JSON.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use bitwarden_ipc::{
    CommunicationBackend, CommunicationBackendReceiver, Endpoint, ErrorKind, HostId,
    InMemorySessionRepository, IncomingMessage, IpcClient, IpcClientExt as _, IpcClientImpl,
    IpcErrorKind, NoiseCryptoProvider, OutgoingMessage, RpcHandler, RpcRequest, RpcRequestInfo,
    Source,
    discover::{DiscoverHandler, DiscoverResponse},
};
use nibwarden_ipc::{BrowserCall, Request};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, mpsc};
use zeroize::Zeroizing;

/// Messages from the extension, waiting for the client; it reads them as they come.
const INCOMING_BUFFER: usize = 64;

/// The SDK client, answering the extension; dropping it ends the session.
pub struct Bridge {
    incoming: broadcast::Sender<IncomingMessage>,
    _client: Arc<dyn IpcClient>,
}

impl Bridge {
    /// Starts the client. Messages to the extension go to `out`; questions go to the
    /// daemon at `socket`.
    pub async fn start(out: mpsc::Sender<Value>, socket: Arc<Option<PathBuf>>) -> Self {
        let (incoming, _) = broadcast::channel(INCOMING_BUFFER);
        let backend = Backend {
            out,
            incoming: incoming.clone(),
        };
        let client = Arc::new(IpcClientImpl::new(
            NoiseCryptoProvider::new(),
            backend,
            InMemorySessionRepository::new(HashMap::new()),
        ));
        // The extension's handshake: it only logs the version.
        client
            .register_rpc_handler(DiscoverHandler::new(DiscoverResponse {
                version: format!("nibwarden {}", env!("CARGO_PKG_VERSION")),
            }))
            .await;
        client
            .register_rpc_handler(StatusHandler(socket.clone()))
            .await;
        client
            .register_rpc_handler(UnlockHandler(socket.clone()))
            .await;
        client.register_rpc_handler(VerifyHandler(socket)).await;
        if client.start(None).await.is_err() {
            eprintln!("nibwarden-browser-host: the SDK IPC client did not start");
        }
        Self {
            incoming,
            _client: client,
        }
    }

    /// Hands the client one message from the extension, if it is an SDK IPC message for
    /// the desktop app's renderer. Returns whether it was one.
    pub fn deliver(&self, message: &Value) -> bool {
        if message.get("type").and_then(Value::as_str) != Some("bitwarden-ipc-message") {
            return false;
        }
        match parse(message) {
            Some(incoming) => {
                // No receiver yet only before the client started; then nothing to tell.
                let _ = self.incoming.send(incoming);
            }
            None => eprintln!("nibwarden-browser-host: an SDK IPC message not for the desktop"),
        }
        true
    }
}

/// The SDK message in a `bitwarden-ipc-message`, as the client receives it: from the
/// extension's background, which is the only endpoint on this port.
fn parse(message: &Value) -> Option<IncomingMessage> {
    #[derive(Deserialize)]
    struct Serialized {
        destination: Endpoint,
        payload: Vec<u8>,
        #[serde(default)]
        topic: Option<String>,
    }
    let inner: Serialized = serde_json::from_value(message.get("message")?.clone()).ok()?;
    // nibwarden answers as the desktop app's renderer only; its main process has nothing
    // the extension asks for.
    if inner.destination != Endpoint::DesktopRenderer {
        return None;
    }
    Some(IncomingMessage {
        payload: inner.payload,
        destination: inner.destination,
        source: Source::BrowserBackground { id: HostId::Own },
        topic: inner.topic,
    })
}

/// A message to the extension, as the desktop app sends one: wrapped as forwarded from its
/// renderer, which tells the extension who sent it.
fn wrap(message: OutgoingMessage) -> Value {
    json!({
        "type": "forwarded-bitwarden-ipc-message",
        "originalSource": Source::DesktopRenderer,
        "message": {
            "destination": message.destination,
            "payload": message.payload,
            "topic": message.topic,
        },
    })
}

/// The transport under the SDK client: this host's stdin and stdout.
struct Backend {
    out: mpsc::Sender<Value>,
    incoming: broadcast::Sender<IncomingMessage>,
}

struct Receiver(Mutex<broadcast::Receiver<IncomingMessage>>);

/// The browser closed the port: the extension is gone.
#[derive(Debug)]
struct Gone;

impl IpcErrorKind for Gone {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Unreachable
    }
}

#[derive(Debug)]
enum ReceiveError {
    /// The client fell behind and lost messages; the SDK recovers (new handshake).
    Lagged,
    Closed,
}

impl IpcErrorKind for ReceiveError {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::Lagged => ErrorKind::Other,
            Self::Closed => ErrorKind::Fatal,
        }
    }
}

impl CommunicationBackend for Backend {
    type SendError = Gone;
    type Receiver = Receiver;

    async fn send(&self, message: OutgoingMessage) -> Result<(), Gone> {
        self.out.send(wrap(message)).await.map_err(|_| Gone)
    }

    async fn subscribe(&self) -> Receiver {
        Receiver(Mutex::new(self.incoming.subscribe()))
    }
}

impl CommunicationBackendReceiver for Receiver {
    type ReceiveError = ReceiveError;

    async fn receive(&self) -> Result<IncomingMessage, ReceiveError> {
        match self.0.lock().await.recv().await {
            Ok(message) => Ok(message),
            Err(broadcast::error::RecvError::Lagged(_)) => Err(ReceiveError::Lagged),
            Err(broadcast::error::RecvError::Closed) => Err(ReceiveError::Closed),
        }
    }
}

/// One question to nibwardend; `None` when it cannot be asked (the error is printed for
/// the browser's log).
async fn ask<T: DeserializeOwned>(socket: &Option<PathBuf>, call: BrowserCall) -> Option<T> {
    let result = match nibwarden_cli::connect(socket.as_deref(), "nibwarden-browser-host").await {
        Ok(mut client) => client
            .call::<T>(Request::BrowserSdk { call })
            .await
            .map_err(anyhow::Error::from),
        Err(e) => Err(e),
    };
    result
        .inspect_err(|e| eprintln!("nibwarden-browser-host: {e:#}"))
        .ok()
}

/// `BiometricsStatus` of the SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum BiometricsStatus {
    Available,
    #[allow(dead_code)]
    UnlockNeeded,
    #[allow(dead_code)]
    HardwareUnavailable,
    /// The extension shows this as "not enabled in the desktop app": nibwarden is logged
    /// in to another account, or to none.
    NotEnabled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GetBiometricsStatusRequest {
    user_id: String,
}

impl RpcRequest for GetBiometricsStatusRequest {
    type Response = BiometricsStatus;
    const NAME: &str = "GetBiometricsStatus";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnlockBiometricsRequest {
    user_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnlockBiometricsResponse {
    /// The account's key in base64, as the SDK writes a `SymmetricCryptoKey`; `None` when
    /// the user refused or the account is not nibwarden's.
    user_key: Option<Zeroizing<String>>,
}

impl RpcRequest for UnlockBiometricsRequest {
    type Response = UnlockBiometricsResponse;
    const NAME: &str = "UnlockBiometrics";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AuthenticateBiometricsRequest;

impl RpcRequest for AuthenticateBiometricsRequest {
    type Response = bool;
    const NAME: &str = "AuthenticateBiometrics";
}

struct StatusHandler(Arc<Option<PathBuf>>);

impl RpcHandler for StatusHandler {
    type Request = GetBiometricsStatusRequest;

    async fn handle(&self, request: Self::Request, _: RpcRequestInfo) -> BiometricsStatus {
        let call = BrowserCall::Status {
            user_id: request.user_id,
        };
        match ask::<bool>(&self.0, call).await {
            Some(true) => BiometricsStatus::Available,
            _ => BiometricsStatus::NotEnabled,
        }
    }
}

struct UnlockHandler(Arc<Option<PathBuf>>);

impl RpcHandler for UnlockHandler {
    type Request = UnlockBiometricsRequest;

    async fn handle(&self, request: Self::Request, _: RpcRequestInfo) -> UnlockBiometricsResponse {
        let call = BrowserCall::Unlock {
            user_id: request.user_id,
        };
        UnlockBiometricsResponse {
            user_key: ask::<Option<Zeroizing<String>>>(&self.0, call)
                .await
                .flatten(),
        }
    }
}

struct VerifyHandler(Arc<Option<PathBuf>>);

impl RpcHandler for VerifyHandler {
    type Request = AuthenticateBiometricsRequest;

    async fn handle(&self, _: Self::Request, _: RpcRequestInfo) -> bool {
        ask::<bool>(&self.0, BrowserCall::Verify)
            .await
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_extension_sends() {
        // As DesktopIpcTransport.send writes it.
        let message = json!({
            "type": "bitwarden-ipc-message",
            "message": { "destination": "DesktopRenderer", "payload": [1, 2, 3], "topic": "RpcRequest" },
        });
        let incoming = parse(&message).expect("an SDK IPC message");
        assert_eq!(incoming.payload, [1, 2, 3]);
        assert_eq!(incoming.topic.as_deref(), Some("RpcRequest"));
        assert_eq!(
            incoming.source,
            Source::BrowserBackground { id: HostId::Own }
        );
        let main = json!({
            "type": "bitwarden-ipc-message",
            "message": { "destination": "DesktopMain", "payload": [] },
        });
        assert!(parse(&main).is_none());
    }

    #[test]
    fn writes_what_the_extension_reads() {
        let out = wrap(OutgoingMessage {
            payload: vec![9],
            destination: Endpoint::BrowserBackground { id: HostId::Own },
            topic: None,
        });
        // isForwardedIpcMessage, then the IncomingMessage the transport builds.
        assert_eq!(out["type"], "forwarded-bitwarden-ipc-message");
        assert_eq!(out["originalSource"], "DesktopRenderer");
        assert_eq!(out["message"]["payload"], json!([9]));
        assert_eq!(
            out["message"]["destination"],
            json!({ "BrowserBackground": { "id": "Own" } })
        );
    }

    /// The extension's side: the SDK's own client over the conversions its
    /// `DesktopIpcTransport` makes, connected to a bridge.
    struct Extension {
        to_host: mpsc::Sender<Value>,
        from_host: broadcast::Sender<IncomingMessage>,
    }

    impl CommunicationBackend for Extension {
        type SendError = Gone;
        type Receiver = Receiver;

        async fn send(&self, message: OutgoingMessage) -> Result<(), Gone> {
            let sent = json!({
                "type": "bitwarden-ipc-message",
                "message": {
                    "destination": message.destination,
                    "payload": message.payload,
                    "topic": message.topic,
                },
            });
            self.to_host.send(sent).await.map_err(|_| Gone)
        }

        async fn subscribe(&self) -> Receiver {
            Receiver(Mutex::new(self.from_host.subscribe()))
        }
    }

    /// The SDK's handshake and an RPC through the bridge, both ways, as the extension
    /// makes them. Without a daemon, the status comes back as not enabled.
    #[tokio::test]
    async fn talks_with_the_sdk_client() {
        let (host_out, mut from_bridge) = mpsc::channel::<Value>(16);
        let socket = Arc::new(Some(PathBuf::from("/nonexistent/nibwarden.sock")));
        let bridge = Bridge::start(host_out, socket).await;

        let (to_host, mut into_bridge) = mpsc::channel::<Value>(16);
        let (from_host, _) = broadcast::channel(16);
        let extension = Arc::new(IpcClientImpl::new(
            NoiseCryptoProvider::new(),
            Extension {
                to_host,
                from_host: from_host.clone(),
            },
            InMemorySessionRepository::new(HashMap::new()),
        ));
        extension.start(None).await.expect("starts");

        // The host's stdin loop, and the extension's port listener.
        tokio::spawn(async move {
            while let Some(message) = into_bridge.recv().await {
                assert!(bridge.deliver(&message));
            }
        });
        tokio::spawn(async move {
            while let Some(message) = from_bridge.recv().await {
                assert_eq!(message["type"], "forwarded-bitwarden-ipc-message");
                let inner = &message["message"];
                let _ = from_host.send(IncomingMessage {
                    payload: serde_json::from_value(inner["payload"].clone()).unwrap(),
                    destination: serde_json::from_value(inner["destination"].clone()).unwrap(),
                    source: serde_json::from_value(message["originalSource"].clone()).unwrap(),
                    topic: serde_json::from_value(inner["topic"].clone()).unwrap(),
                });
            }
        });

        let within = std::time::Duration::from_secs(10);
        let discovered = tokio::time::timeout(
            within,
            extension.request(
                bitwarden_ipc::discover::DiscoverRequest,
                Endpoint::DesktopRenderer,
                None,
            ),
        )
        .await
        .expect("answers in time")
        .expect("discover");
        assert!(discovered.version.starts_with("nibwarden "));

        let status = tokio::time::timeout(
            within,
            extension.request(
                GetBiometricsStatusRequest {
                    user_id: "00000000-0000-4000-8000-000000000001".into(),
                },
                Endpoint::DesktopRenderer,
                None,
            ),
        )
        .await
        .expect("answers in time")
        .expect("status");
        assert_eq!(status, BiometricsStatus::NotEnabled);
    }

    #[test]
    fn answers_in_the_sdks_json() {
        assert_eq!(
            serde_json::to_value(BiometricsStatus::NotEnabled).unwrap(),
            "NotEnabled"
        );
        assert_eq!(
            serde_json::to_value(UnlockBiometricsResponse { user_key: None }).unwrap(),
            json!({ "user_key": null })
        );
        let request: GetBiometricsStatusRequest =
            serde_json::from_value(json!({ "user_id": "6f1a…" })).unwrap();
        assert_eq!(request.user_id, "6f1a…");
        let _: AuthenticateBiometricsRequest = serde_json::from_value(Value::Null).unwrap();
    }
}
