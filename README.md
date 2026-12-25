# mdnsforwarder

A two-site IPv4 mDNS relay for routed /24 LANs. Run one instance on each Ethernet LAN with its local address and the other host’s address. The existing private route carries discovery datagrams over UDP port 53531. Clients keep using Bonjour or Avahi and connect directly to the advertised service address.

| Site | Local Ethernet IPv4 | Peer IPv4 |
| --- | --- | --- |
| packed | 192.168.1.73 | 192.168.0.142 |
| laked | 192.168.0.142 | 192.168.1.73 |

## Operation

Each instance joins 224.0.0.251 on the interface selected by its local IPv4 address. It accepts peer datagrams through a UDP socket connected to the configured peer IP and port. The design relies on the private SD-WAN for transport security. Keep the host addresses stable and allow UDP 53531 between them. Run only one forwarding path between the two LANs to prevent circulation.

Avahi continues serving local names. The relay remembers multicast datagrams it just injected so it can suppress its own copies while forwarding genuine answers from other processes on the same host. Standard queries requesting a unicast answer are relayed as multicast-response questions. One-shot queries use a separate socket on the far LAN so responders generate ordinary legacy DNS replies with the original query ID. The relay returns those replies to the original address and port. Queries, pending replies, and loop suppression use bounded state. Multicast responses and DNS-SD announcements retain their record data, including goodbye TTLs.

This service forwards IPv4 mDNS traffic. Records can describe IPv6 addresses, but a link-local IPv6 address has meaning only at its originating site.

## Build and install

Build on ARM64 Linux with `cargo build --release --locked`. On Apple Silicon, use the static Linux target:

```sh
rustup target add aarch64-unknown-linux-musl
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld cargo build --release --locked --target aarch64-unknown-linux-musl
```

Install the release binary at `/usr/local/bin/mdnsforwarder` and `deploy/mdnsforwarder.service` at `/etc/systemd/system/mdnsforwarder.service`. Set the following in `/etc/default/mdnsforwarder`, swapping the addresses on laked:

```ini
LOCAL_IPV4=192.168.1.73
PEER_IPV4=192.168.0.142
```

Run `systemctl daemon-reload` and `systemctl enable --now mdnsforwarder` as root. The service runs under an unprivileged dynamic account. Inspect it with `systemctl status mdnsforwarder` and `journalctl -u mdnsforwarder`.

## Unit tests and coverage

Run `scripts/coverage` on Apple Silicon with Docker running, or on ARM64 Linux. Install the target above, the Rust `llvm-tools-preview` component, and `cargo-llvm-cov` first. The command runs the ARM64 Linux unit tests and enforces 100% line, function, and region coverage of the application. On macOS the tests run in an isolated Linux container. Tests exercise real UDP sockets, legacy and multicast forwarding, local publishers, malformed inputs, bounded state, and OS error handling. Failure tests use per-thread Linux seccomp rules to return errors from socket calls.

## Integration tests

Run `scripts/integration-test` on ARM64 Linux or Apple Silicon with Python 3,
Docker Compose, and the Rust target above. The script builds the release
binary and runs two relays, a router, and two Avahi hosts on separate Docker
bridges. Keep 10.88.1.0/24 and 10.88.2.0/24 free in Docker. The containers
use NET_ADMIN to configure routes and simulate network faults. The script
removes the containers and networks on exit.

The suite checks discovery in both directions, HTTP access, service updates
and withdrawal, concurrent clients, duplicate packets, peer recovery and
network disruption. It also checks memory and open file counts after 30
seconds of sustained queries. For a longer run, use
`LOAD_SECONDS=3600 scripts/integration-test`.

GitHub Actions runs both suites on every pull request. To run them manually,
select **Actions → Tests → Run workflow** once the workflow is on main.
