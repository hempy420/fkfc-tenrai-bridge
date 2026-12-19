# fkfc-tenrai-bridge

**In plain English:** this lets you mine Tenrai (TRAI) on your own, without a
pool, with any number of rigs. You run a Tenrai node (`tenraid`), you run this
program next to it, and you point your rigs at it. Every block a rig finds is
paid straight to the address that rig logs in with.

**New here?** Go straight to the [easy start](#easy-start).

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
- **A live screen** in the terminal with the rigs, the log and a settings menu.
- **Settings and Log pages on the dashboard**, behind an admin password, so
  settings can be changed from a browser.
- **A developer fee** of 0.5%, taken only from miners that agree to it with the
  `devfee` password option. See [below](#developer-fee).

## Why use it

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

## Compared with the official bridge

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

## Easy start

No building needed. You need a Linux computer (any 64-bit Intel or AMD one)
that runs a Tenrai node, and one or more mining rigs on the same home or farm
network.

1. **Run a Tenrai node and let it catch up.** Follow
   [Tenrai's own guide](https://docs.tenrai-technologies.org/) for `tenraid`.
   It is ready when it says it is synced.

2. **Download the bridge** on the same computer and unpack it:

   ```sh
   wget https://github.com/hempy420/fkfc-tenrai-bridge/releases/download/fkfc-v0.1.0/fkfc-tenrai-bridge-0.1.0-linux-x86_64.tar.gz
   tar -xzf fkfc-tenrai-bridge-0.1.0-linux-x86_64.tar.gz
   cd fkfc-tenrai-bridge-0.1.0
   ```

3. **Check that it can talk to your node:**

   ```sh
   ./fkfc-tenrai-bridge --check
   ```

   The last line should be `Node OK, template OK, ready to mine`. If it says
   the node is not synced, wait and try again.

4. **Start it:**

   ```sh
   ./fkfc-tenrai-bridge --listen 0.0.0.0:28720 --plain-lan
   ```

   A live screen appears with your rigs and the log. Only computers on your
   own network can connect; nothing is opened to the internet.

5. **Point your rigs at it.** In your mining software:

   | Setting | Value |
   | --- | --- |
   | Pool | `stratum+tcp://<IP of the bridge computer>:28720` |
   | Wallet / user | `<your TRAI address>.<a name for the rig>` |
   | Password | `x` |

   The blocks a rig finds are paid straight to the address it logs in with.
   The bridge never holds your coins.

6. **Watch it.** On the bridge computer open `http://127.0.0.1:28771/` in a
   browser. To see the dashboard from other computers on your network, add
   `--api-bind 0.0.0.0:28771` to the start command.

**Keeping it running.** Closing the terminal stops the bridge. Start it inside
`screen` or `tmux`, or as a service, to keep it going; there is a
[service example](#run-it-as-a-service) below.

**Changing settings later.** Press `S` on the live screen, or use the
dashboard's Settings page (see [Changing settings](#changing-settings)).

## Which miners can connect

The miner has to speak Tenrai's mining protocol
([tenrai-mining-v1](../../protocol/tenrai-mining-v1.md)); a Stratum miner made
for another coin will not work.

| Miner | Port to open on the bridge | How |
| --- | --- | --- |
| A miner with plain Tenrai Stratum, on your own network | Plain LAN | `--listen 0.0.0.0:28720 --plain-lan` |
| Tenrai's official `tenrai-miner`, on the bridge's own computer | Plain, local | nothing extra: `--stratum stratum+tcp://127.0.0.1:28720` |
| Tenrai's official `tenrai-miner`, on another computer | Encrypted (TLS) | add `--listen-tls 0.0.0.0:28721`; the official miner refuses plain Stratum to another computer |
| A miner using Tenrai's v2 protocol | Encrypted v2 | add `--listen-v2-tls 0.0.0.0:28722` |

All of these can be open at the same time. For the encrypted ports the bridge
makes its own certificate on the first start; the miner must be told to trust
it, as the [official guide](UPSTREAM-README.md) describes. A real certificate
for a domain name can be given with `--tls-cert` and `--tls-key`.

To take miners from the internet, see
[Running a public bridge](#running-a-public-bridge).

**If a rig does not connect:** check the IP address and port, check that the
rig is on the same private network (or listed in `--allow`), and look at the
log (`L` on the screen): a refused rig is named there with the reason.

## Running a public bridge

You can open the bridge to miners on the internet, so that people without a
node of their own can solo mine through yours. This uses the encrypted ports,
which are the official bridge's and work the same way here.

```sh
fkfc-tenrai-bridge --listen-tls 0.0.0.0:28721 --listen-v2-tls 0.0.0.0:28722 --public --autoban
```

Then forward those two ports from your router or firewall to the bridge's
computer, and give miners the address:

```sh
tenrai-miner -a <their TRAI address> --stratum stratum+tls://<your address>:28721 -w rig1
```

What to know before you do:

- **It is still solo mining, not a pool.** Each miner is paid directly for the
  blocks that miner finds. Nothing is shared out, and you never hold anyone's
  coins.
- **Only the encrypted ports can face the internet.** A plain port refuses a
  public address, and `--plain-lan` takes private addresses only. Miners on a
  public bridge therefore need a miner with Tenrai's TLS (TLS 1.3 with the
  X25519MLKEM768 key exchange), such as the official `tenrai-miner`.
- **Say who may connect.** The bridge will not start on a public address
  until you choose: `--public` for everyone, `--password-file` for people you
  give a password to, or `--allow` for certain addresses.
- **The certificate.** Without one of your own the bridge makes a certificate
  on the first start and says where it is. Miners must then be given that
  `.crt` file and start with `--tls-ca <file>`; without it they refuse to
  connect. Add `--tls-name <your host name or public IP>` so the certificate
  carries the address miners use. With a certificate for a real domain name
  (`--tls-cert`, `--tls-key`) miners need nothing extra.
- **Protect it.** Turn on `--autoban`, and set `--max-clients` and
  `--max-clients-per-ip` to what your computer can carry: the bridge rechecks
  the proof of work of every share, so many miners mean real processor use.
- **Keep the dashboard private.** Do not forward its port with the admin
  password set; it is plain HTTP. Leave `--api-bind` on `127.0.0.1`, or put a
  TLS proxy with its own login in front.
- **You are not paid for running it.** There is no operator fee. The only fee
  in the bridge is the developer fee, which a miner pays only by opting in.

Every one of these settings is also on the screen (`S`) and the dashboard's
Settings page.

## Run it as a service

A systemd unit that runs the bridge inside `screen`, so the live screen can be
opened at any time with `screen -x traibridge` as the bridge's user:

```ini
[Unit]
Description=fkfc-tenrai-bridge
After=network-online.target

[Service]
User=tenrai-bridge
WorkingDirectory=/var/lib/fkfc-tenrai-bridge
ExecStart=/usr/bin/screen -DmS traibridge /opt/fkfc-tenrai-bridge/fkfc-tenrai-bridge --config /var/lib/fkfc-tenrai-bridge/settings.json
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

Without `screen`, use the program directly in `ExecStart`; it then prints its
log to the journal.

## Quick start for the command line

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
