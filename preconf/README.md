# BAM Preconfirmations

BAM Preconfirmations are a stream of the transactions a BAM-connected leader has
**committed to executing**, published before those transactions are shredded and
propagated across the network.

This folder holds the public protobuf definition of the stream. For the full
documentation, see [bam.dev — Preconfirmations](https://bam.dev/docs/bam/preconfirmations/).

## How to get access

The stream is distributed through Jito's partners, who handle pricing, onboarding,
connection details and support. Jito does not sell the stream directly, and you do not
need an account with Jito.

- **Helius:** [pre-confirmations documentation](https://www.helius.dev/docs/pre-confirmations/overview)
- **Triton:** [customer onboarding](https://customers.triton.one/onboarding/)

## What a preconfirmation is

When a BAM Node schedules a batch, it sends the batch to the leader. The leader commits to
executing it and confirms back to the node, and that confirmation triggers publication of
the batch's transactions on the stream.

- **A commitment, not a prediction.** Pending work that has not been scheduled and
  committed is never streamed.
- **Not finality.** The leader can still skip its slot, or the block can land on a fork.
  A preconfirmation says what will execute *if* the block lands.
- **BAM leaders only.** Non-BAM leaders, and BAM validators that have opted out, produce no
  preconfirmations.

## Files

| File | Contents |
| --- | --- |
| [`preconf.proto`](preconf.proto) | The `PreconfStream` gRPC service. **This is the current definition.** |
| [`preconf-auth.proto`](preconf-auth.proto) | An earlier copy of the same service, without `execution_success` or `stage`. Kept for reference; use `preconf.proto`. |
| [`src/main.rs`](src/main.rs) | A runnable Rust subscriber. |

## Wire format

`PreconfStream` is a server-streaming gRPC service, served over TLS on port `50062`:

```protobuf
service PreconfStream {
  rpc Subscribe(PreconfSubscribeRequest) returns (stream PreconfUpdate);
}
```

### `PreconfUpdate`

Each update carries one transaction.

| Field | Type | Meaning |
| --- | --- | --- |
| `slot` | `uint64` | The leader slot the transaction is scheduled for |
| `sequence_id` | `uint32` | The batch it was scheduled in |
| `bundle_position` | `uint32` | Its position within that batch |
| `is_revert_on_error` | `bool` | `true` if the batch is all-or-nothing (a bundle) |
| `transaction` | `bytes` | The serialized transaction |
| `execution_success` | `optional bool` | Whether the transaction executed successfully, once the validator has reported it. Absent when the outcome is not yet known — always absent on `PRECONF_STAGE_DISPATCHED`. |
| `stage` | `PreconfStage` | Which edge of the forwarding path produced this update |

### `PreconfStage`

| Value | Meaning |
| --- | --- |
| `PRECONF_STAGE_UNSPECIFIED` (0) | Stage not reported. What a node that predates the field sends, and the default for unset. |
| `PRECONF_STAGE_DISPATCHED` (1) | BAM has dispatched the transaction to the leader. Earliest possible notice, published **before** the leader confirms. |
| `PRECONF_STAGE_COMMITTED` (2) | The leader reported `COMMITTED` — it has committed to including the transaction. |

### Reading updates

The stream publishes both edges, so **each transaction can appear twice** — once as
`PRECONF_STAGE_DISPATCHED` and again as `PRECONF_STAGE_COMMITTED`. Deduplicate on the
transaction signature and branch on `stage`:

- `PRECONF_STAGE_DISPATCHED` is the low-latency notice. It arrives before the leader has
  confirmed anything, so it is weaker than a preconfirmation: dispatched work can still miss
  the slot (for example the leader's recording window closes first), in which case no commit
  edge follows and the transaction never lands. `execution_success` is always absent here.
- `PRECONF_STAGE_COMMITTED` is the preconfirmation proper — the leader has committed to
  including the transaction — plus `execution_success` once the validator has reported it.

Operators can withhold the dispatch edge for work dispatched too close to the end of the
leader's slot, since that work is the most likely to miss. When that happens the commit edge is
still published, so a transaction may appear only once, as `PRECONF_STAGE_COMMITTED`. Never
assume a dispatch edge precedes every commit edge.

## Finding a node

The BAM node registry publishes the list of healthy mainnet BAM nodes. It is refreshed every
60 seconds.

```sh
curl -sS https://mainnet.registry.bam.jito.wtf/v1/nodes | jq .
```

```json
{
  "generated_at": "2026-12-09T18:05:30.64027Z",
  "nodes": [
    { "ip": "63.254.163.37", "grpc_port": 50056, "region": "tyo-mainnet-bam-2-tee" },
    { "ip": "208.91.109.115", "grpc_port": 50056, "region": "tyo-mainnet-bam-1-tee" }
  ]
}
```

- **Use the `ip` as given.** It is the identity the node's TLS certificate is issued for, so
  connecting to it verifies cleanly. See [Connecting](#connecting).
- **Ignore `grpc_port`.** That is the validator port, a different service. The preconf stream
  is on **`50062`**.
- **The `region` field is the node's name.** The text before the first `-` is its region
  (`tyo` is Tokyo).

To list the stream endpoints in one region:

```sh
curl -sS https://mainnet.registry.bam.jito.wtf/v1/nodes \
  | jq -r '.nodes[] | select(.region | startswith("tyo")) | "https://\(.ip):50062"'
```

```
https://63.254.163.37:50062
https://208.91.109.115:50062
```

Most regions have more than one node. Preconfirmations are latency-sensitive, so prefer a node
close to you, and be ready to fail over to another from the same list.

The `<region>.mainnet.bam.jito.wtf` names keep working during the registry migration and are
retired after it. Each now points at a single node in its region, so take node IPs from the
registry rather than resolving those names.

## Connecting

The stream is served over TLS. Connect with an `https://` endpoint and a TLS-enabled channel.

- **Connect by IP, not by hostname.** BAM nodes are issued **IP-only** certificates covering
  the address the [registry](#finding-a-node) publishes. Connecting to
  `https://<hostname>:50062` sends a server name the node has no certificate for, and the
  handshake is refused (see [Troubleshooting](#troubleshooting-accessdenied)). To confirm what
  a node serves:

  ```sh
  echo | openssl s_client -connect <node-ip>:50062 -alpn h2 2>/dev/null \
    | openssl x509 -noout -ext subjectAltName -dates
  ```

- **Ordinary system trust roots are enough.** The certificate is issued by a public ACME CA
  (Let's Encrypt), so no custom CA bundle is needed. Some gRPC clients (notably `tonic`) do not
  load system roots unless you ask, so enable them explicitly.
- **No client certificate.** The listener does not request one; mTLS is not used. Authentication
  is the `x-bam-pubkey` header plus a signed slot, described below.
- **ALPN must offer `h2`.** Any standard gRPC client does this already; raw TLS tooling may not.
- **Certificates rotate.** They are short-lived (about a week) and renewed in the background,
  hot-swapped without dropping in-flight connections. Never pin a certificate, key or expiry;
  pin only the endpoint.

### Authentication (`PreconfSubscribeRequest`)

Subscribers authenticate with an allowlisted Ed25519 keypair. Access is granted through the
distribution partners above.

1. Send your public key, base58-encoded, in the `x-bam-pubkey` gRPC metadata header.
2. Set `slot` to a recent slot of your choosing. It must be no more than 64 slots behind the
   node's current slot, and not in the future.
3. Set `signature` to the Ed25519 signature of that slot, encoded as 8 bytes little-endian.

A key that is not allowlisted is rejected with `PERMISSION_DENIED`. A missing key, a stale
or future slot, or a bad signature is rejected with `UNAUTHENTICATED`. A subscriber that
cannot keep up with the stream has updates dropped, so read it promptly.

Authorization is re-checked continuously, not just at subscribe time: a key removed from the
allowlist while connected gets a `PERMISSION_DENIED` status and the stream is closed.

### Troubleshooting: `AccessDenied`

```
transport error: received fatal alert: AccessDenied
```

This is a **TLS** alert from the node, raised before any gRPC call exists — so despite the
name it says nothing about your subscriber key or the allowlist. It means the node's
certificate resolver found no certificate matching the name your client asked for, and
aborted the handshake.

Almost always the cause is connecting by hostname to a node holding an IP-only certificate.
Dial the IP literal from the [registry](#finding-a-node) instead:

```sh
# Refused: asks for "tyo.mainnet.bam.jito.wtf", no matching certificate.
https://tyo.mainnet.bam.jito.wtf:50062

# Works: the IP matches the certificate, and the client asks for no name.
https://63.254.163.37:50062
```

This is a certificate-name check, not a downgrade: the certificate is verified against the
same public CA chain either way. The [subscriber in this crate](src/main.rs) rewrites a
hostname endpoint to the IP it resolves to, but pass a registry IP: the regional names are
being retired, and each resolves to only one node in its region.

A real authorization failure looks different — it is a gRPC status, arriving *after* the
handshake succeeds:

```
code: PermissionDenied, message: "pubkey is not authorized"
```

That one means the key is genuinely not on the allowlist.

## Example client

[`src/main.rs`](src/main.rs) is a complete, compiling subscriber — run it with `cargo run`.
The transport-specific part is the channel:

```rust
use tonic::transport::{ClientTlsConfig, Endpoint};

// `with_enabled_roots` activates the roots enabled by tonic's `tls-*-roots` features.
// Without it the channel trusts nothing and every handshake fails.
let tls = ClientTlsConfig::new().with_enabled_roots();

// The host must match a name on the node's certificate, which is currently the node's IP
// rather than its hostname.
let channel = Endpoint::from_static("https://203.0.113.10:50062")
    .tls_config(tls)?
    .connect()
    .await?;

let mut client = PreconfStreamClient::new(channel);
```

The `Subscribe` call then carries the `PreconfSubscribeRequest`, the `x-bam-pubkey` metadata
header, and the signed-slot proof. For the full flow — loading the keypair, signing the slot,
setting the header, and handling both stages — see [`src/main.rs`](src/main.rs).

## Learn more

- [Preconfirmations for searchers](https://bam.dev/docs/bam/preconfirmations/searchers/)
- [Preconfirmations for validators](https://bam.dev/docs/bam/preconfirmations/validators/)
- [BAM preconfirmations are live](https://bam.dev/blog/bam-preconfirmations-are-live/) (launch announcement)
