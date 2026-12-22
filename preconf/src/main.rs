//! Reference subscriber for the BAM preconfirmation stream.
//!
//! Subscribes over TLS and prints one line per update. Authentication is the `x-bam-pubkey`
//! header plus an Ed25519 signature over a recent slot.
//!
//! ```sh
//! # A hostname endpoint is resolved to its IP before connecting, because BAM nodes are
//! # issued IP-only certificates.
//! cargo run -- \
//!     --endpoint https://preconf.example.com:50062 \
//!     --keypair ./subscriber-keypair.json \
//!     --slot 370000000
//! ```

use anyhow::{bail, Context, Result};
use clap::Parser;
use ed25519_dalek::{Signer, SigningKey};
use prost::bytes::Bytes;
use tonic::{
    metadata::MetadataValue,
    transport::{Channel, ClientTlsConfig, Endpoint, Uri},
    Request,
};

use crate::proto::{
    preconf_stream_client::PreconfStreamClient, PreconfStage, PreconfSubscribeRequest,
    PreconfUpdate,
};

/// Generated from `preconf.proto` by `build.rs`.
mod proto {
    tonic::include_proto!("bam_preconf");
}

/// Metadata key carrying the subscriber's base58 pubkey. The node rejects a request without it.
const PUBKEY_METADATA_KEY: &str = "x-bam-pubkey";

#[derive(Parser)]
#[command(about = "Subscribe to a BAM preconfirmation stream")]
struct Args {
    /// Stream endpoint, for example `https://preconf.example.com:50062`. Must be `https://`:
    /// the stream is served over TLS.
    #[arg(long, env = "BAM_PRECONF_ENDPOINT")]
    endpoint: String,

    /// Path to the allowlisted subscriber keypair, as a JSON array of 64 bytes
    /// (the Solana CLI keypair format).
    #[arg(long, env = "BAM_PRECONF_KEYPAIR")]
    keypair: std::path::PathBuf,

    /// Slot to sign for the freshness proof. The node rejects a slot in the future, or more
    /// than 64 slots behind its own, so read it from an RPC `getSlot` immediately before
    /// connecting.
    #[arg(long)]
    slot: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let signing_key = read_keypair(&args.keypair)?;
    let pubkey = bs58::encode(signing_key.verifying_key().to_bytes()).into_string();
    println!("subscribing as {pubkey} to {}", args.endpoint);

    let channel = connect(&args.endpoint).await?;
    let mut client = PreconfStreamClient::new(channel);

    let request = subscribe_request(&signing_key, &pubkey, args.slot)?;
    let mut stream = client
        .subscribe(request)
        .await
        .context("subscribe rejected")?
        .into_inner();

    while let Some(update) = stream.message().await.context("stream failed")? {
        print_update(&update);
    }

    println!("stream closed by server");

    Ok(())
}

/// Builds the TLS channel.
///
/// The node serves an ACME-issued certificate from a public CA, so the system trust store is
/// enough — there is no CA bundle to ship. It does not request a client certificate, so there
/// is no client identity to configure either.
///
/// The endpoint host must match a SAN on that certificate. BAM nodes are issued **IP-only**
/// certificates, so a hostname endpoint is always resolved to its address and the connection
/// made to the IP literal. See [`resolve_endpoint_to_ip`] for why.
async fn connect(endpoint: &str) -> Result<Channel> {
    if !endpoint.starts_with("https://") {
        bail!("endpoint must start with https://");
    }

    let dial = resolve_endpoint_to_ip(endpoint).await?;
    if dial != endpoint {
        println!("resolved {endpoint} to {dial} to match the node's IP certificate");
    }

    // `with_enabled_roots` activates the roots enabled by tonic's `tls-*-roots` features; this
    // crate enables `tls-native-roots`. Without it the channel trusts nothing and every
    // handshake fails.
    let tls = ClientTlsConfig::new().with_enabled_roots();

    Endpoint::from_shared(dial.clone())
        .with_context(|| format!("invalid endpoint: {dial}"))?
        .tls_config(tls)
        .context("invalid TLS config")?
        .connect()
        .await
        .with_context(|| format!("failed to connect to {dial}"))
}

/// Rewrites an endpoint's hostname to the IP it resolves to, leaving everything else as-is.
///
/// BAM nodes are commonly issued certificates whose only SAN is the node's IP address.
/// Connecting by hostname sends that name as SNI, the node's resolver finds no certificate for
/// it, and the handshake dies with a fatal `AccessDenied` alert before any gRPC status exists.
/// Connecting to the IP literal instead makes rustls use `ServerName::IpAddress`, which omits
/// SNI (per RFC 6066, which forbids literal addresses there) and verifies the certificate
/// against its IP SAN — a full check against the public CA, not a weakened one.
///
/// An endpoint that is already an IP literal is returned untouched.
async fn resolve_endpoint_to_ip(endpoint: &str) -> Result<String> {
    let uri: Uri = endpoint
        .parse()
        .with_context(|| format!("invalid endpoint: {endpoint}"))?;
    let host = uri.host().context("endpoint has no host")?;

    // Bracketed IPv6 literals arrive from `Uri::host` with the brackets still attached.
    let unbracketed = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    if unbracketed
        .unwrap_or(host)
        .parse::<std::net::IpAddr>()
        .is_ok()
    {
        return Ok(endpoint.to_owned());
    }

    let port = uri.port_u16().unwrap_or(443);
    let address = tokio::net::lookup_host((host, port))
        .await
        .with_context(|| format!("cannot resolve {host}"))?
        .next()
        .with_context(|| format!("{host} resolved to no addresses"))?;

    // Re-render the authority with the IP, preserving scheme, port and path.
    let authority = match address.ip() {
        std::net::IpAddr::V4(ip) => format!("{ip}:{port}"),
        std::net::IpAddr::V6(ip) => format!("[{ip}]:{port}"),
    };
    let mut parts = uri.into_parts();
    parts.authority = Some(
        authority
            .parse()
            .with_context(|| format!("resolved address is not a valid authority: {authority}"))?,
    );

    Ok(Uri::from_parts(parts)
        .context("cannot rebuild endpoint with resolved IP")?
        .to_string())
}

/// Assembles the authenticated `Subscribe` request.
///
/// Authentication is two parts, and both are required:
/// 1. the base58 pubkey in the `x-bam-pubkey` metadata header, which the node checks against
///    its subscriber allowlist;
/// 2. an Ed25519 signature over the slot, little-endian, proving possession of the key and
///    binding the request to a recent point in time so it cannot be replayed later.
fn subscribe_request(
    signing_key: &SigningKey,
    pubkey: &str,
    slot: u64,
) -> Result<Request<PreconfSubscribeRequest>> {
    let signature = signing_key.sign(&slot.to_le_bytes());

    let mut request = Request::new(PreconfSubscribeRequest {
        slot,
        signature: Bytes::from(signature.to_bytes().to_vec()),
    });

    let pubkey: MetadataValue<_> = pubkey.parse().context("pubkey is not valid metadata")?;
    request.metadata_mut().insert(PUBKEY_METADATA_KEY, pubkey);

    Ok(request)
}

fn print_update(update: &PreconfUpdate) {
    let stage = match PreconfStage::try_from(update.stage) {
        Ok(PreconfStage::Dispatched) => "DISPATCHED",
        Ok(PreconfStage::Committed) => "COMMITTED",
        Ok(PreconfStage::Unspecified) => "UNSPECIFIED",
        Err(_) => "UNKNOWN",
    };

    let execution = match update.execution_success {
        Some(true) => "success",
        Some(false) => "failed",
        None => "unknown",
    };

    println!(
        "{stage} slot={} seq_id={} bundle_position={} bundle_length={} revert_on_error={} execution={execution} tx_bytes={}",
        update.slot,
        update.sequence_id,
        update.bundle_position,
        update.bundle_length,
        update.is_revert_on_error,
        update.transaction.len(),
    );
}

/// Reads a Solana CLI keypair file: a JSON array of 64 bytes, the 32-byte secret scalar
/// followed by the 32-byte public key.
fn read_keypair(path: &std::path::Path) -> Result<SigningKey> {
    let contents =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let bytes: Vec<u8> = serde_json::from_str(&contents)
        .with_context(|| format!("{} is not a JSON array of bytes", path.display()))?;

    let secret: [u8; 32] = bytes
        .get(..32)
        .and_then(|slice| slice.try_into().ok())
        .context("keypair file must contain at least 32 bytes")?;

    Ok(SigningKey::from_bytes(&secret))
}
