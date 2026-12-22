# BAM preconfirmation subscriber

A runnable Rust example that subscribes to the BAM preconfirmation stream.

**Documentation:** [bam.dev/docs/bam/preconfirmations](https://bam.dev/docs/bam/preconfirmations/).
See [Direct stream](https://bam.dev/docs/bam/preconfirmations/direct-stream/) for how to
get access, find a node, authenticate and read updates.

## Run the example

You need Rust, `protoc` and an approved keypair.

```sh
cargo run -p bam-preconf-subscriber -- \
  --endpoint https://<node-ip>:50062 \
  --keypair ./subscriber-keypair.json \
  --slot <recent-slot>
```
