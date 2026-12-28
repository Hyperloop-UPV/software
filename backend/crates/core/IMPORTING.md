# Importing `software-core` from another repository

`software-core` is not published on crates.io. Other projects, such as a
sniffer or a simulator, depend on it straight from this repository through
Cargo's git support.

## Requirements

- **Rust 1.98 or newer.** Older toolchains stop with `rustc X is not supported
  by the following package`. The `rust-toolchain.toml` in `backend/` only
  applies inside this repository, so pin the version in yours:

  ```toml
  # rust-toolchain.toml
  [toolchain]
  channel = "1.98.0"
  ```

- **No credentials.** The repository is public.
- **Disk space and patience the first time.** Cargo clones the whole monorepo,
  about 550 MB. Later builds reuse the copy in `~/.cargo/git`, which is worth
  caching in CI.

## Add the dependency

```toml
[dependencies]
software-core = { git = "https://github.com/Hyperloop-UPV/software", tag = "v12.0.0-alpha-1", features = ["net"] }
```

Cargo finds the crate by name inside the repository, so the path to
`backend/crates/core` is not needed. In Rust code the name takes an
underscore: `use software_core::...`.

## Choose a version

Use exactly one of these keys:

- `tag = "v12.0.0-alpha-1"`: a release. The best default. The crate exists from
  `v12.0.0-alpha` onwards; earlier tags do not contain it.
- `rev = "09d8a573"`: a specific commit, for a change that has no release yet.
- `branch = "develop"`: the latest merged code. It can break your build on any
  update.

The crate's own version stays at `0.1.0` and does not signal breaking changes.
What identifies the code you are using is the tag or the commit.

Commit your `Cargo.lock`: it records the exact commit, so everyone on the
project builds the same code.

## Choose the features

No feature is enabled by default. `model`, `adj` and `protocol` are always
available and need none.

- `net`: TCP and UDP connections to the boards, on tokio.
- `git`: downloads and updates the ADJ, including `adj::auto_adj`.
- `ntp`: NTP server, on tokio.
- `logger`: writes CSV, text and JSON files.
- `files`: copies, moves and removes those files. Enables `logger`.
- `host`: snapshot of the machine and the user. Enables `logger`.
- `trace`: file output for `tracing`.
- `http`: serializable response types built from the ADJ. It does not include a
  server.

`pcap` is declared but has no code behind it yet: today it only enables `net`.

`net` and `ntp` expose async functions, so your project also needs its own
`tokio` 1.x dependency to run them.

## Example

This program prints every data packet that arrives over UDP. It needs no
features.

```rust
use std::{error::Error, net::UdpSocket, path::Path};

use software_core::{
    adj,
    protocol::{Index, udp},
};

fn main() -> Result<(), Box<dyn Error>> {
    // A local clone of https://github.com/Hyperloop-UPV/adj
    let adj = adj::load_from_dir(Path::new("adj"))?;
    let index = Index::new(&adj.pod_data, Some(&adj.info.message_levels));

    // `ports.UDP` in the ADJ's general_info.json
    let socket = UdpSocket::bind("0.0.0.0:50400")?;
    let mut buffer = [0; 65_535];

    loop {
        let (length, sender) = socket.recv_from(&mut buffer)?;
        match udp::decode_datagram(&buffer[..length], &index) {
            Ok(packet) => println!("{sender}: {packet:?}"),
            Err(error) => eprintln!("{sender}: {error}"),
        }
    }
}
```

To browse the full API from your project:

```bash
cargo doc --open -p software-core --no-deps
```

## Update

- With `tag` or `rev`, change the value in `Cargo.toml` and build again.
- With `branch`, the commit in `Cargo.lock` stays fixed until you run:

  ```bash
  cargo update -p software-core
  ```

## Work against a local clone

To try changes to `software-core` without pushing them, leave the dependency as
it is and add this to the `Cargo.toml` at the root of your workspace:

```toml
[patch."https://github.com/Hyperloop-UPV/software"]
software-core = { path = "../software/backend/crates/core" }
```

The path is relative to that `Cargo.toml`. The URL must match the one in the
dependency. Remove the section before you commit, since the path only exists on
your machine.

## What is not inherited

Lints and build profiles belong to this workspace and do not reach yours. In
particular, `station` builds its releases with `panic = "abort"`. If your
project needs the same behavior, set it in your own `[profile.release]`.
