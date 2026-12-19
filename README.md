# fkfc-tenrai-bridge

**Solo mine Tenrai (TRAI) with your own rigs, the easy way.** You run a Tenrai
node, you run this bridge next to it, and you point your rigs at it. Every
block a rig finds is paid straight to that rig's address. It is not a pool and
it never holds your coins.

This is an independent fork of the Stratum bridge in
[Tenrai](https://github.com/Tenrai-Technologies-Official/tenrai). It is not
made or endorsed by Tenrai Technologies.

**[Download](https://github.com/hempy420/fkfc-tenrai-bridge/releases)** ·
**[Easy start, six steps](bins/stratum-bridge/README.md#easy-start)** ·
**[Full guide](bins/stratum-bridge/README.md)**

## Why use it instead of the official bridge

- **Less set-up.** Rigs on your own network just connect: no certificates to
  make and no trust settings on every rig.
- **You can see what is going on.** A live screen and a web dashboard show
  every rig, its hashrate, its shares and the blocks it found.
- **You can change things without the command line.** Settings are on the
  screen and in the browser, checked before they are saved.
- **Fewer lost minutes.** Rigs keep their difficulty across reconnects, and a
  backup node takes over when the main one is down.
- **Nothing to build.** One program to download and run.
- **Still solo, still yours.** Every block is paid straight to the address the
  rig logs in with. The bridge is not a pool and never holds coins.

If you run one rig on the same computer as the node, or you want encrypted
connections everywhere, the official bridge does that already and this fork
adds little for you.

## What is different

| | Official bridge | fkfc-tenrai-bridge |
| --- | --- | --- |
| Rigs on your network without TLS set-up | No: plain Stratum only on the bridge's own computer | Yes, with `--plain-lan`; private addresses only |
| Live screen in the terminal | No, a scrolling log | Yes: rigs, log, settings menu, restart |
| Change settings from the browser | No | Yes, behind an admin password, with restart |
| Change settings without editing files | No | Yes, on the screen or the dashboard; every change is checked before it is saved |
| Difficulty after a rig reconnects | Starts again from the start difficulty | Carries on where the rig left off |
| If the node goes down | Mining stops until it is back | Switches to a backup node and back (`--backup-node`) |
| Check before starting | None | `--check` tests node, sync, work and settings |
| A block the node refuses | A log line | Also saved to a file with the reason (`--block-dir`) |
| Why it stopped | Not said | In the log |
| Download | Part of the Tenrai release | One static program for any 64-bit Linux |
| Mining protocol, share checking, TLS, v2, dashboard, bans | Yes | The same code, unchanged |
| Fee | None | 0.5%, only from miners that opt in; none otherwise |
| Who maintains it | Tenrai Technologies | An independent fork; follows upstream releases |

The mining protocol is untouched, so any miner that works with the official
bridge works with this one in the same way. See
[which miners can connect](bins/stratum-bridge/README.md#which-miners-can-connect).

**Want to let others mine through your node?** The bridge can be opened to the
internet over its encrypted ports; see
[running a public bridge](bins/stratum-bridge/README.md#running-a-public-bridge).

## About this repository

It is a fork of the whole Tenrai repository so that it stays easy to compare
and to bring up to date. Only `bins/stratum-bridge` differs, plus one
end-to-end test of it in `bins/miner/tests` and a small logging hook in
`crates/mining`. The node, wallet, miner and consensus code are upstream's,
unchanged. Upstream's own README follows.

# Tenrai

This workspace contains the Tenrai node, CLI wallet, miner and Stratum bridge.
TRAIDAG produces blocks in parallel with TenQ proof of work and finalizes them
with a stake quorum.
TSP-2 provides confidential TRAI transfers.

## Mainnet node requirements

| Resource | Minimum | Recommended |
| --- | --- | --- |
| CPU | 3 cores | 6 cores |
| RAM | 8 GB | 12 to 16 GB |
| Internet connection | 50 Mbit/s | 100 Mbit/s |
| Storage | Fast SSD | NVMe SSD |

### Disk space

Use these estimates to size the SSD for sustained full load on mainnet.

| Node configuration | SSD space at full load |
| --- | --- |
| Pruned node with 1 day of history | Up to 256 GB |
| Pruned node with 2 days of history | 512 GB |
| Full node | 512 GB |

See the [node setup guide](https://docs.tenrai-technologies.org/run/node/#requirements) for platform support, peer ports and configuration.

## Build

```sh
cargo build --workspace --release --locked
```

Rustup uses `rust-toolchain.toml`. Install a C and C++ compiler and libclang.

| Platform | Build dependencies |
| --- | --- |
| Debian or Ubuntu | `sudo apt install build-essential clang libclang-dev` |
| Fedora | `sudo dnf install gcc gcc-c++ clang clang-devel` |
| macOS | `xcode-select --install` |
| Windows | Visual Studio Build Tools with C++ and LLVM. Set `LIBCLANG_PATH` to the LLVM `bin` directory if bindgen cannot find it. |

The binaries are in `target/release/` by default, with a `.exe` suffix on
Windows. The miner loads CUDA and OpenCL at runtime. The TSP-2 proving crates
use their own pinned nightly toolchains.

## Docker

Run a mainnet node from the repository root. Compose defaults to `full` storage.

```sh
docker compose up --build -d
docker compose logs -f tenraid
```

Compose configuration is documented for the
[node](bins/tenraid/README.md#docker), [validator](bins/tenraid/README.md#docker-validator),
[Stratum bridge](bins/stratum-bridge/UPSTREAM-README.md#docker) and
[wallet daemon](bins/wallet/README.md#docker-daemon).

## Development node

Start a local development node with its development validator.

```sh
cargo run --locked -p tenraid -- run --network development --data-dir ./.tenrai --dev-validator --p2p-role bootstrap --listen 127.0.0.1 --mine-when-not-synced
```

In another terminal, create a development wallet and get its receive address.

```sh
cargo run --locked -p tenrai-wallet-cli -- --network development init
cargo run --locked -p tenrai-wallet-cli -- --network development address
```

Start the CPU miner with that address.

```sh
cargo run --locked -p tenrai-miner -- --cpu-only -a '<development-address>'
```

Use a dedicated node data directory for each network.

## Documentation

| Component | Guide |
| --- | --- |
| `tenraid` | [Node commands and configuration](bins/tenraid/README.md), [Linux installation](docs/operations/linux-servers.md), [networking and client events](docs/operations/networking-readiness.md) |
| `tenrai-wallet` | [Wallet and daemon](bins/wallet/README.md) |
| `tenrai-miner` | [Mining and devices](bins/miner/README.md) |
| `fkfc-tenrai-bridge` | [The fork's bridge](bins/stratum-bridge/README.md), [upstream options](bins/stratum-bridge/UPSTREAM-README.md) |
| Protocol | [Specifications](protocol/), [capacity](protocol/traidag-capacity-v1.md), [upgrades](protocol/traidag-upgrades-v1.md) |
| TSP-2 | [Private payments](protocol/tsp2-zk-v1.md), [Q1 construction](docs/tsp2/zk-protocol-spec.md), [parameters](docs/tsp2/security-parameters.md) |
| Release | [Signing](docs/runbooks/release-signing.md), [qualification suites](docs/runbooks/mainnet-production-ci.md) |

See [network manifests](config/) and [consensus parameters](crates/primitives/src/params/).

## Checks

```sh
cargo fmt -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked -p tenrai-primitives -p tenrai-wire --lib
```

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

[Website](https://tenrai-technologies.org/) · [Docs](https://docs.tenrai-technologies.org/) · [Discord](https://discord.tenrai-technologies.org/)
