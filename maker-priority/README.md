# MPP - Maker Prioritization Plugin
This repository contains resources for onboarding to the BAM MPP Plugin.

The Plugin TPU operates as a UDP server and will expect wire format Solana transactions exactly as they are received on UDP TPUs.

We recommend sending price updates to every BAM node in the [BAM node registry](#finding-bam-nodes) to avoid maintaining complex leader tracking logic.

## Usage

Transactions are sent in an identical binary format to the standard TPU.

Legacy, v0, and v1 transactions are all supported:

| Version | Max wire size | Priority fee read from |
| ------- | ------------- | ---------------------- |
| Legacy / v0 | 1232 bytes | `SetComputeUnitPrice` Compute Budget instruction |
| v1 | 4096 bytes | Inline transaction config (`priority_fee_lamports` and `compute_unit_limit`) |

This assumes you have sent a configuration to Jito Labs. Configurations should include per-market:
- The public key of the signer you intend to use for sending transactions
- The public key of the writable account being updated for a particular market
- The instruction data offset and length of the seqno/nonce for the enrolled program

### Configuration requirements

Jito Labs checks every configuration on-chain before enrolling or changing it, and may re-check enrolled configurations at any time. A configuration that fails these checks is not enrolled, and a change to a program whose existing configuration fails them is held until the failing entries are removed.

- **Program**: deployed and executable on the network you are enrolling on. Mainnet and testnet are configured separately, so a program deployed only on testnet cannot be enrolled on mainnet.
- **Writable accounts (markets)**: each must be owned by the enrolled program, normally a PDA of that program. Accounts owned by any other program are rejected.
- **Accounts not yet created**: each writable account should exist on-chain when you request enrollment. If a market will be created later, say so in your request so it can be enrolled ahead of time.
- **Signer**: a plain wallet (owned by the System Program) that pays the transaction fee. It must not also be one of your writable accounts, and it can be enrolled for only one program.
- **Retired markets**: when you close a market account or stop using a signer, ask Jito Labs to remove it from your configuration.

Transaction packets are expected to:
- Have only a single signer
- That signer is enrolled in the plugin
- The transaction packet can be associated with a specific market via account keys
- A nonce/seqno is extractable from the transaction packet
- Pay a priority fee of at least 1 lamport per compute unit:
  - Legacy / v0: a `SetComputeUnitPrice` Compute Budget instruction of at least 1 lamport (1,000,000 micro-lamports) per compute unit
  - v1: an inline `priority_fee_lamports` of at least 1 lamport × the inline `compute_unit_limit`, and a non-zero `compute_unit_limit`. A Compute Budget instruction in a v1 transaction does not count toward this floor
- Instructions programs other than the enrolled program and Compute Budget will be rejected by the plugin TPU
- Writes to accounts other than enrolled writable accounts will be rejected by the plugin TPU

## Recommendations
- Since Maker transactions are prioritized for top of the batch, the set loaded accounts data size instruction is often overkill when considering the minimum compute unit price of 1 lamport per compute unit and top of batch prioritization
- To avoid complex leader tracking logic, we recommend sending price updates to every node in the BAM node registry
- Fetch the registry every 60 seconds so your destinations follow nodes as they join, drain or fail over. See [Finding BAM Nodes](#finding-bam-nodes)


## Am I Enrolled? 

Query any BAM node from the [registry](#finding-bam-nodes) by IP to see if your signer and program are enrolled.

```
curl -sS https://63.254.180.11:9443/api/v1/mpp/config
```

## What Validators on the Leader Schedule are Connected to BAM Nodes?

```
curl -sS https://explorer.bam.dev/api/v1/validators
```


## What Nodes are Connected to a Validator?

```
curl -sS https://63.254.180.11:9443/api/v1/validators
```

## Finding BAM Nodes

The BAM node registry publishes the list of healthy BAM nodes that are accepting traffic. Send to the node IPs in this list rather than to regional DNS names.

| Network | Registry |
| ------- | -------- |
| Mainnet | `https://mainnet.registry.bam.jito.wtf/v1/nodes` |
| Testnet | `https://testnet.registry.bam.jito.wtf/v1/nodes` |

```
curl -sS https://mainnet.registry.bam.jito.wtf/v1/nodes | jq .
```

```json
{
  "generated_at": "2026-12-09T18:05:30.64027Z",
  "nodes": [
    { "ip": "63.254.180.11", "grpc_port": 50056, "region": "sea-mainnet-bam-1-tee" },
    { "ip": "63.254.180.13", "grpc_port": 50056, "region": "sea-mainnet-bam-2-tee" }
  ]
}
```

Use each node's `ip` with these ports. `grpc_port` is the validator port; MPP does not use it.

| Endpoint | Address |
| -------- | ------- |
| Plugin TPU (UDP) | `<ip>:5012` |
| HTTP API (`/api/v1/mpp/config`, `/api/v1/validators`) | `https://<ip>:9443` |

> **Important:** anything using port `9090` for the BAM node API should use
> `9443` instead. `9443` is the TLS version of the BAM node API, and `9090` is
> scheduled to be removed on February 1, 2027.

List every plugin TPU destination:

```
curl -sS https://mainnet.registry.bam.jito.wtf/v1/nodes | jq -r '.nodes[] | "\(.ip):5012"'
```

- **Fetch the registry every 60 seconds.** It is regenerated every 60 seconds and only lists nodes that are healthy right now.
- **Connect to the HTTP API by IP.** Each node's TLS certificate names its IP address, so an HTTPS request to a regional DNS name fails the certificate check. Use normal certificate verification; no pinning or custom CA is needed.
- **Targeting the leader's node (optional).** Look up the leader in `https://explorer.bam.dev/api/v1/validators` and match its `bam_node_connection` to a `region` in the registry. That value reflects the validator's connection within about the last minute; it does not predict a switch. Sending to every node avoids this.

The plugin TPU, the wire format, enrollment and the fee floor are unchanged.

### Migrating from regional hostnames

The `<region>.{mainnet,testnet}.bam.jito.wtf` names and the plain-HTTP API on port 9090 keep working until **February 1, 2027**, when port 9090 and the regional names are retired. Regional names also no longer cover every node: each one points at a single node in its region, so sending to them alone misses nodes.

| | Before | After |
| - | ------ | ----- |
| Plugin TPU | `sea.mainnet.bam.jito.wtf:5012` | `63.254.180.11:5012` |
| Config | `http://sea.mainnet.bam.jito.wtf:9090/api/v1/mpp/config` | `https://63.254.180.11:9443/api/v1/mpp/config` |
| Validators | `http://sea.mainnet.bam.jito.wtf:9090/api/v1/validators` | `https://63.254.180.11:9443/api/v1/validators` |

## MPP Transaction Endpoint

This endpoint is designed to provide insight into the lifecycle of an MPP transaction within the BAM node. This endpoint returns transaction events exclusively for transactions that have passed MPP checks in the plugin TPU and is not a general transaction events data source.

**Important**: This endpoint is heavily rate-limited and is intended solely for MPP failed transaction debugging. The rate-limit is set to 250 requests over 10 seconds.

Query for events related to a specific transaction signature. Event types include:

- `received` - The transaction was received by the plugin TPU and passed packet-level / enrollment checks. Transactions will have a 'received' event only if the packet arrived at the BAM node with an upcoming or current connected leader slot.
- `forwarded` - The transaction was forwarded to the connected leader for potential inclusion in the block. If a transaction was not forwarded, it was likely received too late in the leader rotation.
- `commit_attempted` - The connected leader attempted to commit the transaction state. This event will include a reason for failure if the transaction was not committed.


```http
GET /api/v1/mpp/transaction?txSignature={txSignature}
```

#### Query Parameters

| Parameter     | Type   | Required | Description                                           |
|---------------|--------|----------|-------------------------------------------------------|
| `txSignature` | string | Yes      | The base58 encoded transaction signature to query.    |

#### Response Schema

**TransactionEventResponse**
```rust
struct TransactionResponse {
    pub events: Vec<TransactionEvent>,
}

struct TransactionEvent {
    pub timestamp: u64,
    pub signature: String,
    pub slot: u64,
    // Event types include: received, forwarded, commit_attempted
    pub event_type: String,
    // Populated on received and commit_attempted events only.
    pub event_status: String,
    // Populated on 'received' events only. 'tpu' or 'ptpu'
    pub entrypoint: String,
    // Unique identifier for the batch in which the transaction was scheduled
    pub batch_uuid: Option<String>,
}
```

**Commit Attempt Statuses**
- `COMMITTED`
- `ALREADY_PROCESSED`
- `INVALID_ACCOUNT_FOR_FEE`
- `ACCOUNT_NOT_FOUND`
- `OUTSIDE_LEADER_SLOT`
- `BLOCKHASH_NOT_FOUND`
- `POH_TIMEOUT`
- `WOULD_EXCEED_MAX_ACCOUNT_COST_LIMIT`
- `MAX_LOADED_ACCOUNTS_DATA_SIZE_EXCEEDED`

**Example query and response**
```bash
curl -sS "https://explorer.bam.dev/api/v1/mpp/transaction?txSignature=8Y99GGBg8u4nqLuVSdyCiooc1vGJtwXEd2MQxmAnj9u2GaSznoDxhYuH9m5z1P4UTrb6YGNjpFFGHNkLwUvJvtn" | jq .
[
  {
    "timestamp": 1777396897285,
    "signature": "8Y99GGBg8u4nqLuVSdyCiooc1vGJtwXEd2MQxmAnj9u2GaSznoDxhYuH9m5z1P4UTrb6YGNjpFFGHNkLwUvJvtn",
    "slot": 416263413,
    "event_type": "received",
    "event_status": "Ok(())",
    "entrypoint": "ptpu",
    "batch_uuid": "96c3c20a-12d6-4059-b17b-742334fad3c6"
  },
  {
    "timestamp": 1777396897309,
    "signature": "8Y99GGBg8u4nqLuVSdyCiooc1vGJtwXEd2MQxmAnj9u2GaSznoDxhYuH9m5z1P4UTrb6YGNjpFFGHNkLwUvJvtn",
    "slot": 416263413,
    "event_type": "forwarded",
    "event_status": "",
    "entrypoint": "",
    "batch_uuid": "96c3c20a-12d6-4059-b17b-742334fad3c6"
  },
  {
    "timestamp": 1777396897320,
    "signature": "8Y99GGBg8u4nqLuVSdyCiooc1vGJtwXEd2MQxmAnj9u2GaSznoDxhYuH9m5z1P4UTrb6YGNjpFFGHNkLwUvJvtn",
    "slot": 416263413,
    "event_type": "commit_attempted",
    "event_status": "COMMITTED",
    "entrypoint": "",
    "batch_uuid": "96c3c20a-12d6-4059-b17b-742334fad3c6"
  }
]
```

## MPP Batch Endpoint

This endpoint returns timing information for a specific BAM batch auction within a slot. Use the `batch_uuid` from the transaction endpoint to look up the batch window for transactions scheduled in that batch.

```http
GET /api/v1/mpp/batch/{slot}/{batch}
```

#### Path Parameters

| Parameter | Type   | Required | Description                                      |
|-----------|--------|----------|--------------------------------------------------|
| `slot`    | u64    | Yes      | The leader slot containing the MPP batch.        |
| `batch`   | string | Yes      | The UUID of the MPP batch to query.              |

#### Response Schema

**BatchResponse**
```rust
struct BatchResponse {
    pub slot: u64,
    pub batch_uuid: String,
    // Unix timestamp in nanoseconds when the batch opened.
    pub batch_start_time: u64,
    // Unix timestamp in nanoseconds when the batch closed.
    pub batch_end_time: u64,
}
```

**Example query and response**
```bash
curl -sS "https://explorer.bam.dev/api/v1/mpp/batch/425651119/1ef30c93-2a2c-466d-9f63-210d81a9446d" | jq .
[
  {
    "slot": 425651119,
    "batch_uuid": "1ef30c93-2a2c-466d-9f63-210d81a9446d",
    "batch_start_time": 1781136355462961432,
    "batch_end_time": 1781136355473540361
  }
]
```
