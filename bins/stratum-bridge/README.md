# fkfc-tenrai-bridge

**In plain English:** this lets you mine Tenrai (TRAI) on your own, without a
pool, with any number of rigs. You run a Tenrai node (`tenraid`), you run this
program next to it, and you point your rigs at it. Every block a rig finds is
paid straight to the address that rig logs in with.

It is a fork of the official
[tenrai-stratum-bridge](https://github.com/Tenrai-Technologies-Official/tenrai/tree/main/bins/stratum-bridge)
(Apache-2.0, built on upstream `v0.1.0-mainnet.20261217`). Everything the
official bridge does, it still does in the same way: Stratum V1 and V2,
post-quantum TLS, the dashboard, per-worker difficulty, autoban, and the
recheck of every share's proof of work. The official guide, with every option,
is kept as [UPSTREAM-README.md](UPSTREAM-README.md). On top, the fork adds what
a farm of rigs on its own network needs:

- **Plain Stratum on your own network** (`--plain-lan`): the official bridge
  takes unencrypted miners on this machine only. With `--plain-lan`, a
  `--listen` address may be a private LAN address, so rigs on your network
  connect without TLS set-up. Only private addresses (10.x, 172.16-31.x,
  192.168.x) are let in, or just the ranges you name with `--allow`. Public
  listen addresses still need TLS.
- **Backup nodes** (`--backup-node`): more `tenraid`s, used in order when the
  main one stops answering or is not synced for three checks in a row; back to
  the main one once it has been healthy for three checks in a row. A found
  block that the node in use does not answer for is offered to the others.
- **A reconnecting rig starts where it was**: the share difficulty its last
  session ended on is kept for a day, so a restart does not begin at the start
  difficulty again.
- **A check before you start** (`--check`): asks the node for everything mining
  needs (chain, sync state, a template), checks the backup nodes and the
  settings, prints what it found and ends with `Node OK, template OK, ready to
  mine`.
- **Refused blocks are saved** (`--block-dir`): every block the node refuses is
  written as a small JSON file with the node's reason, for inspection.
- **The log says why the bridge stopped** (Ctrl-C, SIGTERM, SIGHUP, SIGQUIT).
- **A developer fee** of 0.5%, taken only from miners that agree to it with the
  `devfee` password option. See [below](#developer-fee).

## Quick start

1. **A synced node.** Mainnet `tenraid` with its mining control on
   `127.0.0.1:28702` (the default). Check with `fkfc-tenrai-bridge --check`.
2. **Run it** on the same machine as the node, for rigs on your network:

   ```sh
   fkfc-tenrai-bridge --listen 192.168.1.50:28720 --plain-lan --allow 192.168.1.0/24
   ```

   `192.168.1.50` is this machine's LAN address and `192.168.1.0/24` your
   rigs' network. For miners across the internet use TLS instead, as in the
   [upstream guide](UPSTREAM-README.md): `--listen-tls 0.0.0.0:28721`.
3. **Point the rigs at it.** Pool `stratum+tcp://192.168.1.50:28720`, user
   `<your TRAI address>.<rig name>`, any password (`d=<difficulty>` pins the
   share difficulty).

   The miner must be able to use plain stratum to another machine. Tenrai's
   own `tenrai-miner` only does that to the machine it runs on; for it, open a
   TLS listener with `--listen-tls` as the [official guide](UPSTREAM-README.md)
   describes.

The dashboard is at `http://127.0.0.1:28771/` on the bridge's machine, and the
log prints the table of rigs every minute.

Settings can also live in `fkfc-tenrai-bridge.json` next to the program; it is
created with the defaults on the first start, and the command line wins.

**Keep a plain listener private.** `--plain-lan` has no encryption and no
password: the address list decides who may mine. Without `--allow` that is
every private address; name your rigs' network to narrow it, and never forward
the port from the internet.

## The screen

Started in a terminal, the bridge shows a live screen: the figures, the table
of rigs and the newest log lines. `S` opens the settings, `L` the whole log,
`R` restarts the bridge, `Q` stops it (both ask first), `Esc` goes back.
`--no-screen` prints the plain log instead, and so does any start without a
terminal, such as a service. To have the screen for a service, run the bridge
inside `screen` or `tmux` and attach to it when you want to look.

## Changing settings

Settings live in the settings file, a JSON file with one entry per option. The
screen (`S`) and the dashboard's **Settings** page both edit it:

- A change is checked the same way a start checks it, so a wrong value is
  refused with the reason and nothing is saved.
- A saved change is used from the next start. Both pages offer the restart; it
  takes a few seconds and rigs reconnect by themselves.
- An option given on the command line wins over the file, so the pages show it
  locked. Keep on the command line only what must not be changed from a page.
- Files, passwords and the dashboard's own address are not on the pages; edit
  the settings file for those.

**The dashboard pages need an admin password** and are off without one. Put a
password of at least 8 characters in a file only the bridge's user can read
and start the bridge with `--admin-password-file <FILE>`. The dashboard's
**Settings** and **Log** pages then ask for it. Ten wrong passwords lock the
pages for five minutes. The dashboard is plain HTTP: use the pages on a network
you trust, or put a TLS proxy in front, and do not open the dashboard to the
internet with the admin password set.

## What the fork adds to the options

| Option | Default | Meaning |
| --- | --- | --- |
| `--plain-lan` | off | Lets `--listen` take a private LAN address (or `0.0.0.0`) without TLS. Accepts miners from private addresses only, or from the ranges of `--allow`. A public listen address is refused |
| `--backup-node <HOST[:PORT]>` | | Mining control of a backup node, or its URL; repeatable, used in this order |
| `--block-dir <DIR>` | off | Folder for blocks the node refuses, at most 200 files |
| `--check` | | Check the node, a template, the backup nodes and the settings, print the result and exit |
| `--admin-password-file <FILE>` | off | Turns on the dashboard's Settings and Log pages for whoever gives the password in this file |
| `--no-screen` | off | Print the log instead of showing the live screen in a terminal |
| `--dev-fee-percent <P>` | 0.5 | The developer fee for miners that agree to it (`devfee` in the password), 0 to 5; `0` turns it off for all |

`tenrai_bridge_dev_fee_blocks_total` is added to the Prometheus metrics, the
statistics API has `dev_fee_blocks` in `/v1/stats` and `dev_fee` on each block,
and the dashboard shows the fee setting and marks fee blocks.

## Developer fee

**In plain English:** the bridge is free. Miners that agree to it give one in
every 200 of the blocks they find to the people who made this fork. A miner
that has not agreed is never given fee work, and the operator can switch the
fee off for everyone with one setting.

- **Why the miner has to agree:** Tenrai pays each block to the address
  written in it, and Tenrai's own miner checks every job: work that pays
  another address than its own is refused. So a bridge cannot take a fee
  behind the miner's back, and this one does not try. A miner agrees by
  adding `devfee` to its password, for example `-p devfee` or
  `-p devfee,d=65536`. A miner should only do that if it accepts jobs that pay
  the fee address below; Tenrai's `tenrai-miner` does not, so leave it out
  there.
- **What it does:** for each payout address the bridge counts the blocks the
  node accepted. After 199 that were paid to you, the next block of a miner
  that agreed is mined to the developer address; then it counts again. That is
  0.5% of the blocks, and every address pays only for its own.
- **What it does not do:** shares, hashrate, difficulty and the blocks
  themselves are not touched. A fee block that the node does not accept is not
  counted. The count starts from zero when the bridge starts, so a bridge that
  is restarted often pays less than 0.5%, never more.
- **How to turn it off:** miners simply leave `devfee` out. The operator turns
  it off for every miner with `--dev-fee-percent 0`, or
  `"dev-fee-percent": "0"` in the settings file; the log then says
  `developer fee off` at the start.
- **How to check it:** the start of the log names the rate and the address;
  every fee block is logged with the running count; the dashboard marks fee
  blocks; and the address is public, so the explorer shows what it received.
  The address is `DEV_FEE_ADDRESS_MAINNET` in [src/devfee.rs](src/devfee.rs).
  There is no fee on testnet or a development chain.

## Build

From the repository root, with the toolchain in `rust-toolchain.toml` and a C
and C++ compiler and libclang installed (see the [repository README](../../README.md)):

```sh
AWS_LC_SYS_USE_SYSTEM=0 cargo build --locked --release -p tenrai-stratum-bridge --bin fkfc-tenrai-bridge
```

The package keeps upstream's name, so the fork stays easy to compare and to
bring up to date; the program it builds is `fkfc-tenrai-bridge`.

```sh
cargo test --locked -p tenrai-stratum-bridge
cargo test --locked -p tenrai-miner --test mining   # end to end: node, bridge and miner
```

## Licence

Apache-2.0, like upstream. Copyright 2026 Tenrai Technologies for the official
bridge; the changes of this fork are listed in [CHANGELOG.md](CHANGELOG.md).
This fork is not made or endorsed by Tenrai Technologies.
