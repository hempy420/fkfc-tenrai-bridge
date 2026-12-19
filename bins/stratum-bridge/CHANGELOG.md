# Changelog of fkfc-tenrai-bridge

The fork's own versions. The package version stays the version of the upstream
release the fork is built on.

## 0.1.0 - 2026-12-19

The first release, on upstream `tenrai-stratum-bridge` 0.1.0
(`v0.1.0-mainnet.20261217`, commit `7eaf023`). Mining, the share check, the
protocols and the node contract are upstream's.

### Added

- A live screen when started in a terminal: figures, rigs and log, with a
  settings page (`S`), the log (`L`), restart (`R`) and quit (`Q`);
  `--no-screen` turns it off.
- Settings and Log pages on the dashboard, behind `--admin-password-file`.
  Changes are checked like a start checks them, saved to the settings file and
  used after a restart, which the pages can do (`POST /v1/settings`,
  `POST /v1/restart`, `GET /v1/log`).
- The newest 2,000 log lines are kept in memory for those pages.

- `--plain-lan`: a plain `--listen` address may be a private LAN address.
  Miners are accepted from private addresses only, or from the ranges of
  `--allow`. Public listen addresses are refused.
- `--backup-node`: backup nodes with failover after three failed checks in a
  row, return to the main node after three good ones, and found blocks offered
  to the other nodes when the node in use does not answer.
- A worker's share difficulty is kept for a day and its next session starts
  there (not for a difficulty fixed with `d=`).
- `--check`: checks the node, a template, the backup nodes and the settings.
- `--block-dir`: blocks the node refuses are saved with the node's reason.
- The stop reason (Ctrl-C, SIGTERM, SIGHUP, SIGQUIT) in the log.
- A developer fee, 0.5%, for miners that agree to it with `devfee` in the
  password (a miner that checks its payout, as Tenrai's does, would refuse
  such work, so no other miner gets it): per payout address, one accepted
  block in 200 is mined to the developer address. `--dev-fee-percent 0` turns
  it off for all.
  Shown in the log, the dashboard, `/v1/stats` (`dev_fee_blocks`), `/v1/blocks`
  (`dev_fee`) and the metric `tenrai_bridge_dev_fee_blocks_total`.

### Changed

- The dashboard says on every page that this is an independent fork, not made
  or endorsed by Tenrai Technologies, and no longer shows Tenrai's logos or
  copyright line. `/v1/stats` has `fork_version` next to `version` (the
  upstream release).
- The program is `fkfc-tenrai-bridge`, its settings file
  `fkfc-tenrai-bridge.json`, and the certificate it creates
  `fkfc-tenrai-bridge.crt` and `.key`.
- The official guide is kept as `UPSTREAM-README.md`.
